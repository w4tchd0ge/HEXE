//! Text of the Services view: the escape model for scan data, labels of
//! hosts and services, and the import toasts (`docs/ux/target.md` §15).
//!
//! Everything a scan reports (hostnames, banners, script output, CPEs, OS
//! names, nmap arguments, file names) is stored exactly as received and
//! may hold ESC, OSC, C1, NUL, bidi or zero-width characters. It reaches
//! the terminal only through [`esc`]: the message editor's escape model
//! (C3), `\xNN` for ASCII controls and `\u{…}` for every other hidden
//! character, so nothing is dropped and nothing is interpreted.

use std::fmt::Write as _;
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::assets::{
    validate, BatchOutcome, FileOutcome, Host, Hostname, HostnameSource, ImportCounts,
    ImportFormat, ImportRecord, Service, Tunnel,
};
use hexe_core::http::display::is_hidden_char;
use hexe_core::jobs::JobImport;
use hexe_core::net::Scheme;
use hexe_core::scope::{Scope, ScopeStatus};
use hexe_core::sitemap::Origin;

use crate::tools::proxy::columns;

/// `s` safe for the terminal: ASCII controls (NUL, ESC, BEL, DEL) become
/// `\xNN`, other hidden characters (C1, bidi, zero-width, formatting)
/// `\u{…}`, as in the message editor. Everything else is kept.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_control() {
            let _ = write!(out, "\\x{:02x}", u32::from(c));
        } else if is_hidden_char(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// [`esc`] cut to `max` cells with `…`.
pub fn esc_fit(s: &str, max: u16) -> String {
    columns::fit(&esc(s), max)
}

/// The lines of a multi-line text (script output), each escaped. A
/// trailing `\r` before a line break is dropped (CRLF output); a lone
/// `\r` stays visible as `\x0d`. Leading and trailing blank lines go.
pub fn esc_lines(s: &str) -> Vec<String> {
    let mut lines: Vec<String> = s
        .split('\n')
        .map(|l| esc(l.strip_suffix('\r').unwrap_or(l)))
        .collect();
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines
}

/// `s` (already escaped) broken into rows of at most `width` cells.
pub fn wrap(s: &str, width: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthChar;
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw > width && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            w = 0;
        }
        row.push(c);
        w += cw;
    }
    rows.push(row);
    rows
}

/// An address for display and copying: IPv6 in brackets when a port
/// follows.
fn host_part(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

/// Whether `n` may name a host, key a lookup, decide scope or reach the
/// clipboard: it is marked validated **and** still is the canonical form
/// [`validate::hostname`] gives. The flag alone comes from the project
/// database, which a crafted or shared project file controls; checking
/// again keeps control characters out of the clipboard and the scope.
pub fn is_valid(n: &Hostname) -> bool {
    n.validated && validate::hostname(&n.name).is_ok_and(|c| c == n.name)
}

/// What a user calls the host and what tools connect to: its first
/// address, else its first validated name. Never an unvalidated name.
pub fn host_name(h: &Host) -> String {
    match h.addresses.first() {
        Some(ip) => ip.to_string(),
        None => first_valid(h).map(|n| n.name.clone()).unwrap_or_default(),
    }
}

/// The first validated hostname, if any.
pub fn first_valid(h: &Host) -> Option<&Hostname> {
    h.hostnames.iter().find(|n| is_valid(n))
}

/// The first unvalidated hostname, if any.
pub fn first_unverified(h: &Host) -> Option<&Hostname> {
    h.hostnames.iter().find(|n| !is_valid(n))
}

/// `host:port` (IPv6 bracketed).
pub fn host_port(h: &Host, s: &Service) -> String {
    format!("{}:{}", host_part(&host_name(h)), s.port)
}

/// `443/tcp`.
pub fn port_proto(s: &Service) -> String {
    format!("{}/{}", s.port, s.proto)
}

/// The service name as nmap prints it: `ssl/http` for a TLS tunnel.
pub fn service_name(s: &Service) -> Option<String> {
    let name = s.name.as_deref()?;
    Some(match s.tunnel {
        Some(Tunnel::Ssl) if !name.starts_with("ssl/") => format!("ssl/{name}"),
        _ => name.to_owned(),
    })
}

/// Whether the service speaks TLS: an nmap `ssl` tunnel, or a name that
/// says so (`https`, `ssl/…`).
pub fn is_tls(s: &Service) -> bool {
    s.tunnel.is_some()
        || s.name.as_deref().is_some_and(|n| {
            let n = n.to_ascii_lowercase();
            n.starts_with("https") || n.starts_with("ssl/")
        })
}

/// Whether to show the TLS flag (QA-194): TLS was actually probed. An
/// nmap `ssl` tunnel is always shown (it is a probe result); a name-only
/// guess (`https`, `ssl/…`) is shown only on an open port, since a
/// `filtered` or `closed` port was never probed and the name is a guess.
pub fn shows_tls(s: &Service) -> bool {
    s.tunnel.is_some() || (is_tls(s) && state_has(&s.state, "open"))
}

/// Whether it looks like SMB (S7): nmap's `microsoft-ds`, `netbios-ssn`
/// or `smb`, or TCP 139/445, the services the built-in nxc actions match.
pub fn is_smb(s: &Service) -> bool {
    s.proto == hexe_core::assets::Proto::Tcp
        && (matches!(s.port, 139 | 445)
            || s.name.as_deref().is_some_and(|n| {
                matches!(
                    n.to_ascii_lowercase().as_str(),
                    "microsoft-ds" | "netbios-ssn" | "smb"
                )
            }))
}

/// Whether nmap calls it a web service (`http`, `https`, `http-proxy`,
/// `http-alt`, `ssl/http`, …) on TCP.
pub fn is_http(s: &Service) -> bool {
    s.proto == hexe_core::assets::Proto::Tcp
        && s.name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("http"))
}

/// The site-map origins an HTTP service may appear under: each address,
/// then each validated name, with the scheme nmap suggests first.
pub fn origins(h: &Host, s: &Service) -> Vec<Origin> {
    if !is_http(s) {
        return Vec::new();
    }
    let (first, second) = if is_tls(s) {
        (Scheme::Https, Scheme::Http)
    } else {
        (Scheme::Http, Scheme::Https)
    };
    let hosts: Vec<String> = h
        .addresses
        .iter()
        .map(IpAddr::to_string)
        .chain(
            h.hostnames
                .iter()
                .filter(|n| is_valid(n))
                .map(|n| n.name.clone()),
        )
        .collect();
    [first, second]
        .into_iter()
        .flat_map(|scheme| hosts.iter().map(move |n| Origin::new(scheme, n, s.port)))
        .collect()
}

/// The URL of an HTTP service (`https://www.example:8443/`), if it is one,
/// spelled as every surface spells the target (L5, QA-192): the name tools
/// are pointed at ([`hexe_core::actions::target_name`]), else the address.
pub fn service_url(h: &Host, s: &Service) -> Option<String> {
    if !is_http(s) {
        return None;
    }
    let scheme = if is_tls(s) {
        Scheme::Https
    } else {
        Scheme::Http
    };
    match hexe_core::actions::target_spelling(h) {
        Some(host) => Some(format!("{}/", Origin::new(scheme, &host, s.port).label())),
        None => origins(h, s)
            .into_iter()
            .next()
            .map(|o| format!("{}/", o.label())),
    }
}

/// The name tools are pointed at for `h` and where it came from (L5): the
/// best-ranked name when it validates.
pub fn tool_name(h: &Host) -> Option<(String, HostnameSource)> {
    let name = hexe_core::actions::target_name(h)?;
    let source = h
        .hostnames
        .iter()
        .filter(|n| n.name.eq_ignore_ascii_case(&name))
        .map(|n| n.source)
        .min_by_key(|s| match s {
            HostnameSource::User => 0,
            HostnameSource::Scan | HostnameSource::Import | HostnameSource::Job => 1,
            HostnameSource::Cert => 2,
            HostnameSource::Ptr => 3,
        })?;
    Some((name, source))
}

/// QA-142: the name tools are pointed at when the host's addresses are in
/// scope and that name is not (the detail says so: Run would ask).
pub fn scope_gap(h: &Host, scope: &Scope) -> Option<String> {
    if h.addresses.is_empty()
        || h.addresses
            .iter()
            .any(|a| scope.target_status(&a.to_string()) != ScopeStatus::InScope)
    {
        return None;
    }
    let (name, _) = tool_name(h)?;
    (scope.target_status(&name) != ScopeStatus::InScope).then_some(name)
}

/// The tools' reading of the scope for a host (S3 checks the same): the
/// addresses tools connect to and (L5, QA-142) the name they are pointed
/// at ([`tool_name`], what `{host}` and `{origin}` substitute), or the
/// validated name of a host without an address. A host is in scope only
/// if every one of them is; excluded if any is. Names from PTR records
/// never bring a host without an address in: such a host is read by its
/// first validated name that a PTR record did not give.
pub fn host_scope(h: &Host, scope: &Scope) -> ScopeStatus {
    if h.addresses.is_empty() {
        let name = h
            .hostnames
            .iter()
            .find(|n| is_valid(n) && n.source != HostnameSource::Ptr);
        return match name {
            Some(n) => scope.target_status(&n.name),
            None => ScopeStatus::OutOfScope,
        };
    }
    let mut all_in = true;
    let name = tool_name(h).map(|(n, _)| n);
    for a in h.addresses.iter().map(ToString::to_string).chain(name) {
        match scope.target_status(&a) {
            ScopeStatus::Excluded => return ScopeStatus::Excluded,
            ScopeStatus::OutOfScope => all_in = false,
            ScopeStatus::InScope => {}
        }
    }
    if all_in {
        ScopeStatus::InScope
    } else {
        ScopeStatus::OutOfScope
    }
}

/// Whether a state (`open|filtered`) has the part `want` (`open`).
pub fn state_has(state: &str, want: &str) -> bool {
    state.split('|').any(|p| p.eq_ignore_ascii_case(want))
}

/// `YYYY-MM-DD HH:MM` (UTC).
pub fn stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let day = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        day / 3600,
        day % 3600 / 60
    )
}

fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// `2 new hosts · 5 new services · 1 updated` (what is not zero), or
/// `nothing changed`; without the updates when `updates` is false. A scan
/// with no host up says so first (`0 hosts up · nothing changed`, QA-190).
fn counts_parts(c: &ImportCounts, updates: bool) -> String {
    let mut parts = Vec::new();
    if c.hosts_up() == 0 {
        parts.push("0 hosts up".to_owned());
    }
    if c.hosts_new > 0 {
        parts.push(plural(c.hosts_new, "new host", "new hosts"));
    }
    if c.services_new > 0 {
        parts.push(plural(c.services_new, "new service", "new services"));
    }
    if updates && c.services_updated > 0 {
        parts.push(format!("{} updated", c.services_updated));
    }
    if c.hosts_new == 0 && c.services_new == 0 && (!updates || c.services_updated == 0) {
        parts.push("nothing changed".to_owned());
    }
    parts.join(" · ")
}

/// `2 new hosts · 5 new services · 1 updated` (what is not zero), or
/// `nothing changed`.
pub fn counts_text(c: &ImportCounts) -> String {
    counts_parts(c, true)
}

/// How many things the import skipped (hosts without a usable address,
/// bad ports), for a toast: `2 ports skipped`, `1 host skipped`, `3
/// skipped`; `None` when nothing was.
fn skipped_short(c: &ImportCounts) -> Option<String> {
    let hosts = c.hosts_unaddressed.saturating_add(c.hosts_zoned);
    let ports = c.ports_skipped;
    match (hosts, ports) {
        (0, 0) => None,
        (h, 0) => Some(plural(h, "host skipped", "hosts skipped")),
        (0, p) => Some(plural(p, "port skipped", "ports skipped")),
        (h, p) => Some(format!("{} skipped", h.saturating_add(p))),
    }
}

/// [`skipped_short`] in the fewest words: `3 skipped`.
fn skipped_count(c: &ImportCounts) -> Option<String> {
    let n = c
        .hosts_unaddressed
        .saturating_add(c.hosts_zoned)
        .saturating_add(c.ports_skipped);
    (n > 0).then(|| format!("{n} skipped"))
}

/// What the newest ffuf run dropped (QA-176): `Last run kept 2 of 16
/// hits · 10 invalid · 4 for another host · 2 over the 10000 cap`;
/// `None` when it kept them all.
pub fn tally_text(t: &hexe_core::assets::UrlTally) -> Option<String> {
    if t.dropped() == 0 {
        return None;
    }
    let mut parts = vec![format!(
        "Last run kept {} of {} {}",
        t.kept,
        t.found(),
        if t.found() == 1 { "hit" } else { "hits" }
    )];
    if t.invalid > 0 {
        parts.push(format!("{} invalid", t.invalid));
    }
    if t.foreign > 0 {
        // L1/L4 UX request: name the hosts behind it.
        let mut text = format!("{} for another host", t.foreign);
        if !t.foreign_hosts.is_empty() {
            let named: u64 = t.foreign_hosts.iter().map(|o| o.urls).sum();
            let names: Vec<String> = t.foreign_hosts.iter().map(|o| esc(&o.origin)).collect();
            let more = if named < t.foreign { ", …" } else { "" };
            text.push_str(&format!(" ({}{more})", names.join(", ")));
        }
        parts.push(text);
    }
    if t.capped > 0 {
        parts.push(format!(
            "{} over the {} cap",
            t.capped,
            hexe_core::assets::MAX_URLS_PER_SERVICE
        ));
    }
    Some(parts.join(" · "))
}

/// An ffuf import's counts (L8): `37 URLs on 2 services · 1 new host · 1
/// new service`, or `no URL filed`.
pub fn ffuf_counts_text(c: &ImportCounts) -> String {
    let mut parts = vec![if c.urls_kept > 0 {
        format!(
            "{} on {}",
            plural(c.urls_kept, "URL", "URLs"),
            plural(c.urls_services, "service", "services")
        )
    } else {
        "no URL filed".to_owned()
    }];
    if c.hosts_new > 0 {
        parts.push(plural(c.hosts_new, "new host", "new hosts"));
    }
    if c.services_new > 0 {
        parts.push(plural(c.services_new, "new service", "new services"));
    }
    parts.join(" · ")
}

/// The Imports list's counts line for `r`: a scan's
/// ([`counts_text`]) or an ffuf report's ([`ffuf_counts_text`]).
pub fn record_counts_text(r: &ImportRecord) -> String {
    match r.format {
        ImportFormat::FfufJson | ImportFormat::OpenApi => ffuf_counts_text(&r.counts),
        _ => counts_text(&r.counts),
    }
}

/// What an import skipped, one entry per reason, for the Imports list: a
/// scan's ([`skipped_lines`]) or an ffuf report's (L8: `2 URLs skipped (no
/// service: https://app.test:443 ×2)`, invalid, over a cap).
pub fn record_skipped_lines(r: &ImportRecord) -> Vec<String> {
    if !matches!(r.format, ImportFormat::FfufJson | ImportFormat::OpenApi) {
        return skipped_lines(&r.counts);
    }
    let c = &r.counts;
    let mut out = Vec::new();
    if c.urls_skipped > 0 {
        let names: Vec<String> = r
            .skipped_origins
            .iter()
            .map(|o| format!("{} ×{}", esc(&o.origin), o.urls))
            .collect();
        let named: u64 = r.skipped_origins.iter().map(|o| o.urls).sum();
        let more = if named < u64::from(c.urls_skipped) {
            ", …"
        } else {
            ""
        };
        let on = if names.is_empty() {
            String::new()
        } else {
            format!(": {}{more}", names.join(", "))
        };
        out.push(format!(
            "{} (no service{on})",
            plural(c.urls_skipped, "URL skipped", "URLs skipped")
        ));
    }
    if c.urls_invalid > 0 {
        out.push(format!(
            "{} (malformed, or not a valid http(s) URL)",
            plural(c.urls_invalid, "hit skipped", "hits skipped")
        ));
    }
    if c.urls_capped > 0 {
        out.push(format!(
            "{} (over the {} cap)",
            plural(c.urls_capped, "hit skipped", "hits skipped"),
            hexe_core::tools::MAX_FFUF_HITS
        ));
    }
    out
}

/// The toast after an ffuf report was imported (L8), for `ToastFit`, the
/// preferred first: `Imported ffuf.json · 37 URLs on 2 services · 3
/// skipped`, giving way to `Imported 37 URLs on 2 services · 3 skipped`,
/// …; `Imported ffuf.json · no URL filed · 12 skipped` (Warn) when nothing
/// was filed.
pub fn ffuf_toast(r: &ImportRecord) -> (Vec<String>, crate::toast::ToastLevel) {
    use crate::toast::ToastLevel;
    let c = &r.counts;
    let name = esc(&r.file_name);
    let dropped = c.urls_dropped();
    let skipped = if dropped > 0 {
        format!(" · {dropped} skipped")
    } else {
        String::new()
    };
    if c.urls_kept == 0 {
        let level = if dropped > 0 {
            ToastLevel::Warn
        } else {
            ToastLevel::Info
        };
        return (
            vec![
                format!("Imported {name} · no URL filed{skipped}"),
                format!("Imported · no URL filed{skipped}"),
                "Imported · no URL filed".to_owned(),
            ],
            level,
        );
    }
    let urls = plural(c.urls_kept, "URL", "URLs");
    let on = plural(c.urls_services, "service", "services");
    let new = if c.services_new > 0 {
        format!(" · +{}", plural(c.services_new, "service", "services"))
    } else {
        String::new()
    };
    let mut forms = vec![
        format!("Imported {name} · {urls} on {on}{new}{skipped}"),
        format!("Imported {name} · {urls} on {on}{skipped}"),
        format!("Imported · {urls} on {on}{new}{skipped}"),
        format!("Imported · {urls} on {on}{skipped}"),
        format!("Imported {urls} on {on}{skipped}"),
        format!("Imported · {urls}{skipped}"),
        format!("Imported {urls}"),
    ];
    forms.dedup();
    (forms, ToastLevel::Success)
}

/// The toast after a batch (L8: a glob or an `-oA` set), for `ToastFit`:
/// `Imported 3 files · 2 new hosts · 9 new services · 37 URLs · 1
/// skipped`, giving way to shorter forms. Success, Warn when a file was
/// refused, Error when every one was, Info when none was new.
pub fn batch_toast(b: &BatchOutcome) -> (Vec<String>, crate::toast::ToastLevel) {
    use crate::toast::ToastLevel;
    let records: Vec<&ImportRecord> = b.imported().collect();
    let sum = |f: fn(&ImportCounts) -> u32| {
        records
            .iter()
            .fold(0u32, |n, r| n.saturating_add(f(&r.counts)))
    };
    let (hosts, services, urls) = (
        sum(|c| c.hosts_new),
        sum(|c| c.services_new),
        sum(|c| c.urls_kept),
    );
    let dropped = sum(|c| {
        c.hosts_unaddressed
            .saturating_add(c.hosts_zoned)
            .saturating_add(c.ports_skipped)
            .saturating_add(c.urls_dropped())
    });
    let k = records.len();
    let (dups, skipped, failed) = (b.duplicates(), b.skipped(), b.failed());
    let files = |n: usize| if n == 1 { "file" } else { "files" };
    let mut tail = String::new();
    if dups > 0 && k > 0 {
        tail.push_str(&format!(" · {dups} already in"));
    }
    let skipped_all = skipped.saturating_add(usize::try_from(dropped).unwrap_or(usize::MAX));
    if skipped_all > 0 {
        tail.push_str(&format!(" · {skipped_all} skipped"));
    }
    if failed > 0 {
        tail.push_str(&format!(" · {failed} failed"));
    }
    if k == 0 {
        let level = if failed > 0 {
            ToastLevel::Error
        } else {
            ToastLevel::Info
        };
        let head = if failed > 0 {
            format!("Not imported · {failed} {} refused", files(failed))
        } else if dups > 0 {
            format!("Already imported · {dups} {}", files(dups))
        } else {
            "Nothing imported".to_owned()
        };
        let mut forms = vec![format!("{head}{tail}"), head];
        forms.dedup();
        return (forms, level);
    }
    let mut what = Vec::new();
    let mut short = Vec::new();
    if hosts > 0 {
        what.push(plural(hosts, "new host", "new hosts"));
        short.push(format!("+{hosts}h"));
    }
    if services > 0 {
        what.push(plural(services, "new service", "new services"));
        short.push(format!("+{services}s"));
    }
    if urls > 0 {
        what.push(plural(urls, "URL", "URLs"));
        short.push(plural(urls, "URL", "URLs"));
    }
    if what.is_empty() {
        what.push("nothing new".to_owned());
    }
    let head = format!("Imported {k} {}", files(k));
    let mut forms = vec![
        format!("{head} · {}{tail}", what.join(" · ")),
        format!("{head} · {}{tail}", what.join(" ")),
    ];
    if !short.is_empty() {
        forms.push(format!("{head} · {}{tail}", short.join(" ")));
    }
    forms.push(format!("{head}{tail}"));
    forms.push(head);
    forms.dedup();
    let level = if failed > 0 {
        ToastLevel::Warn
    } else {
        ToastLevel::Success
    };
    (forms, level)
}

/// What a batch refused, for the import prompt (it stays open with it):
/// `1 of 3 files not imported · late.xml: Cannot read this nmap XML · …`;
/// `None` when nothing was refused.
pub fn batch_refusals(b: &BatchOutcome) -> Option<String> {
    let failed: Vec<String> = b
        .files
        .iter()
        .filter_map(|f| match f {
            FileOutcome::Failed { name, reason } => {
                Some(format!("{}: {}", esc(name), refused_line(reason)))
            }
            _ => None,
        })
        .collect();
    if failed.is_empty() {
        return None;
    }
    let n = failed.len();
    let total = b.files.len();
    let files = if total == 1 { "file" } else { "files" };
    Some(format!(
        "{n} of {total} {files} not imported · {}",
        failed.join(" · ")
    ))
}

/// What an import skipped, in full (QA-190): one entry per reason, for
/// the Imports list (`2 ports skipped (bad port number or protocol)`).
pub fn skipped_lines(c: &ImportCounts) -> Vec<String> {
    let mut out = Vec::new();
    if c.hosts_unaddressed > 0 {
        out.push(format!(
            "{} (no usable address or name)",
            plural(c.hosts_unaddressed, "host skipped", "hosts skipped")
        ));
    }
    if c.hosts_zoned > 0 {
        out.push(format!(
            "{} (zoned link-local IPv6, e.g. fe80::1%eth0)",
            plural(c.hosts_zoned, "host skipped", "hosts skipped")
        ));
    }
    if c.ports_skipped > 0 {
        out.push(format!(
            "{} (bad port number or protocol)",
            plural(c.ports_skipped, "port skipped", "ports skipped")
        ));
    }
    out
}

/// Cells a toast may use besides its level glyph.
const TOAST_ROOM: usize = crate::toast::BUDGET - 2;

/// The first of `forms` that fits a toast, else the last one cut.
fn fit_toast(forms: Vec<String>) -> String {
    let last = forms.last().cloned().unwrap_or_default();
    forms
        .into_iter()
        .find(|f| columns::cells(f) <= TOAST_ROOM)
        .unwrap_or_else(|| columns::fit(&last, u16::try_from(TOAST_ROOM).unwrap_or(40)))
}

/// Toast after a file was merged in: what changed, with the file's name
/// when it fits (`Imported scan2.xml · 1 new host · 2 updated`), and
/// what was skipped (`· 2 ports skipped`, QA-190).
pub fn imported_toast(r: &ImportRecord) -> String {
    let c = &r.counts;
    let name = esc(&r.file_name);
    let skipped = skipped_short(c)
        .map(|s| format!(" · {s}"))
        .unwrap_or_default();
    let few = skipped_count(c)
        .map(|s| format!(" · {s}"))
        .unwrap_or_default();
    // The name gives way first, then the updates, then the words of what
    // was skipped, then "new" (`+5000 hosts`, QA-193, never a sum of
    // hosts and services); what was skipped stays as long as it can.
    let mut forms = vec![
        format!("Imported {name} · {}{skipped}", counts_text(c)),
        format!("Imported · {}{skipped}", counts_text(c)),
        format!("Imported · {}{skipped}", counts_parts(c, false)),
        format!("Imported · {}{few}", counts_parts(c, false)),
    ];
    if c.hosts_new > 0 || c.services_new > 0 {
        let word = |n: u32, one: &'static str, many: &'static str| if n == 1 { one } else { many };
        let (h, s) = (c.hosts_new, c.services_new);
        let (hw, sw) = (word(h, "host", "hosts"), word(s, "service", "services"));
        if !few.is_empty() {
            forms.push(format!("Imported +{h} {hw} +{s} {sw}{few}"));
        }
        forms.push(format!("Imported · +{h} {hw} · +{s} {sw}"));
        forms.push(format!("Imported +{h} {hw} +{s} {sw}"));
    }
    forms.push(format!("Imported {}", columns::fit(&name, 30)));
    fit_toast(forms)
}

/// What a finished nmap job's import (L1) says after the job's name in
/// its end toast (L2's `ToastFit` picks the name and the key), the
/// preferred first, and the level: `done · 2 new hosts · 9 services`;
/// `done · same output as before` (Info); `not imported · {reason's
/// head}` (Warn; `nmap not imported · nmap's normal output`).
pub fn job_import_phrases(import: &JobImport) -> (Vec<String>, crate::toast::ToastLevel) {
    use crate::toast::ToastLevel;
    match import {
        JobImport::Duplicate { .. } => (
            vec!["done · same output as before".to_owned()],
            ToastLevel::Info,
        ),
        JobImport::Refused { reason } => (
            vec![
                // The reason with the key when it fits, else just `<name>
                // not imported · <key> shows it` so the key and name stay
                // and the toast is not cut mid-reason (L1/L4; the Jobs row
                // keeps the whole reason).
                format!("not imported · {}", head(reason)),
                "not imported".to_owned(),
            ],
            ToastLevel::Warn,
        ),
        JobImport::Filed(f) => {
            let what = filed_what(f);
            let mut v = Vec::new();
            if !what.is_empty() {
                v.push(format!("done · {} in the Map", what.join(" · ")));
                if let Some(first) = what.first() {
                    v.push(format!("done · {first} in the Map"));
                }
            }
            v.push("done".to_owned());
            (v, ToastLevel::Success)
        }
        JobImport::Imported { hosts_up: 0, .. } => (
            vec![
                "done · 0 hosts up · nothing to add".to_owned(),
                "done · 0 hosts up".to_owned(),
            ],
            ToastLevel::Success,
        ),
        JobImport::Imported {
            hosts_new,
            hosts_up,
            services_seen,
            skipped,
            ..
        } => {
            let (hosts, services) = job_counts(*hosts_new, *hosts_up, *services_seen);
            let skipped = match skipped {
                0 => String::new(),
                n => format!(" · {n} skipped"),
            };
            (
                vec![
                    format!("done · {hosts} · {services}{skipped}"),
                    format!("done · {hosts} · {services}"),
                    format!(
                        "done · +{} hosts · {} services",
                        hosts_new.max(hosts_up),
                        services_seen
                    ),
                ],
                ToastLevel::Success,
            )
        }
    }
}

/// What a job filed into the Map (playtest F4), each part one phrase:
/// `12 URLs`, `3 new hosts`, `2 names`, `1 new service`, `1 TLS result`,
/// `1 SMB result`; empty when nothing went in.
fn filed_what(f: &hexe_core::jobs::MapFiled) -> Vec<String> {
    let mut v = Vec::new();
    if f.urls > 0 {
        v.push(plural(f.urls, "URL", "URLs"));
    }
    if f.hosts_new > 0 {
        v.push(plural(f.hosts_new, "new host", "new hosts"));
    }
    if f.names > 0 && f.names != f.hosts_new {
        v.push(plural(f.names, "name", "names"));
    }
    if f.services_new > 0 {
        v.push(plural(f.services_new, "new service", "new services"));
    }
    if f.tls > 0 {
        v.push(plural(f.tls, "TLS result", "TLS results"));
    }
    if f.smb > 0 {
        v.push(plural(f.smb, "SMB result", "SMB results"));
    }
    v
}

/// `2 new hosts`, else (a rescan) `3 hosts`; and `9 services`.
fn job_counts(hosts_new: u32, hosts_up: u32, services_seen: u32) -> (String, String) {
    let hosts = if hosts_new > 0 {
        plural(hosts_new, "new host", "new hosts")
    } else {
        plural(hosts_up, "host", "hosts")
    };
    (hosts, plural(services_seen, "service", "services"))
}

/// The Jobs › Results head for a job's import (L1), escaped, and how it
/// reads: `Imported into Target › Services as job #4 nmap · 2 new hosts ·
/// 9 services` (ok), `Not imported · <full reason>` (warn), `Same output
/// as an earlier import · nothing changed` (muted).
pub fn job_import_head(import: &JobImport) -> (String, JobImportTone) {
    match import {
        JobImport::Imported {
            name,
            hosts_new,
            hosts_up,
            services_seen,
            skipped,
            ..
        } => {
            let mut text = format!("Imported into Map › surface as {}", esc(name));
            if *hosts_up == 0 {
                text.push_str(" · 0 hosts up · nothing to add");
            } else {
                let (hosts, services) = job_counts(*hosts_new, *hosts_up, *services_seen);
                text.push_str(&format!(" · {hosts} · {services}"));
            }
            if *skipped > 0 {
                text.push_str(&format!(" · {skipped} skipped"));
            }
            (text, JobImportTone::Ok)
        }
        JobImport::Duplicate { .. } => (
            "Same output as an earlier import · nothing changed".to_owned(),
            JobImportTone::Muted,
        ),
        JobImport::Filed(f) => {
            let what = filed_what(f);
            let mut text = if what.is_empty() {
                "Nothing went into the Map".to_owned()
            } else {
                format!("In the Map · {}", what.join(" · "))
            };
            if f.skipped > 0 {
                text.push_str(&format!(" · {} kept in this job only", f.skipped));
                let named: Vec<String> = f
                    .skipped_origins
                    .iter()
                    .map(|o| format!("{} ({})", esc(&o.origin), o.urls))
                    .collect();
                if !named.is_empty() {
                    text.push_str(&format!(": {}", named.join(", ")));
                }
            }
            let tone = if what.is_empty() {
                JobImportTone::Muted
            } else {
                JobImportTone::Ok
            };
            (text, tone)
        }
        JobImport::Refused { reason } => {
            let reason = reason
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(esc)
                .collect::<Vec<_>>()
                .join(" ");
            (format!("Not imported · {reason}"), JobImportTone::Warn)
        }
    }
}

/// How [`job_import_head`] is styled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobImportTone {
    /// Imported.
    Ok,
    /// Refused.
    Warn,
    /// A duplicate.
    Muted,
}

/// Toast when the same bytes were imported before.
pub fn duplicate_toast(r: &ImportRecord) -> String {
    let name = esc(&r.file_name);
    fit_toast(vec![
        format!("Already imported · {name}"),
        format!("Already imported · {}", columns::fit(&name, 20)),
    ])
}

/// The first clause of an engine reason (up to ` · `), escaped: what a
/// toast has room for (`the scan file ends early`).
fn head(reason: &str) -> String {
    let first = reason.lines().next().unwrap_or(reason);
    let clause = first.split(" · ").next().unwrap_or(first);
    // L4 review: `this is nmap's normal output` reads as a toast without
    // its `this is ` (`Not imported · nmap's normal output`).
    let clause = clause.strip_prefix("this is ").unwrap_or(clause);
    esc(clause)
}

/// Toast when the import was refused: the reason's first clause; the
/// prompt shows it in full (QA-184).
pub fn refused_toast(reason: &str) -> String {
    fit_toast(vec![format!("Not imported · {}", head(reason))])
}

/// The import prompt's error for an engine reason, in full (QA-184):
/// escaped, capitalised, one line (the prompt wraps it).
pub fn refused_line(reason: &str) -> String {
    let mut text = reason
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(esc)
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(c) = text.get(..1) {
        // Engine errors start lower-case ("no such file · …").
        let up = c.to_ascii_uppercase();
        text.replace_range(..1, &up);
    }
    text
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use hexe_core::assets::{ImportFormat, ImportId};

    #[test]
    fn esc_keeps_text_and_escapes_every_hidden_character() {
        assert_eq!(esc("nginx 1.24"), "nginx 1.24");
        assert_eq!(esc("a\u{1b}]52;c;aGk=\u{7}"), "a\\x1b]52;c;aGk=\\x07");
        assert_eq!(esc("\0\u{7f}"), "\\x00\\x7f");
        assert_eq!(esc("\u{9b}31m"), "\\u{9b}31m", "C1 CSI");
        assert_eq!(esc("\u{202e}gpj\u{200b}"), "\\u{202e}gpj\\u{200b}");
        assert_eq!(esc("tab\there"), "tab\\x09here");
        for s in ["\u{1b}[2J", "\u{9b}", "\u{202e}", "x\u{0}y"] {
            assert!(esc(s).chars().all(|c| !is_hidden_char(c)), "{s:?}");
        }
    }

    #[test]
    fn script_lines_drop_crlf_and_blank_edges() {
        assert_eq!(
            esc_lines("\n  256 aa:bb (ECDSA)\r\n  x\ry\n\n"),
            ["  256 aa:bb (ECDSA)", "  x\\x0dy"]
        );
        assert_eq!(wrap("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(wrap("", 4), [""]);
    }

    fn svc(
        port: u16,
        state: &str,
        name: Option<&str>,
        tunnel: Option<hexe_core::assets::Tunnel>,
    ) -> Service {
        use hexe_core::assets::{HostId, Proto, ServiceId};
        Service {
            source: None,
            id: ServiceId(1),
            host_id: HostId(1),
            proto: Proto::Tcp,
            port,
            state: state.to_owned(),
            name: name.map(str::to_owned),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel,
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: UNIX_EPOCH,
            last_seen: UNIX_EPOCH,
            last_import: None,
            seen_in_last_import: true,
        }
    }

    #[test]
    fn tls_flag_shows_only_for_probed_tls() {
        use hexe_core::assets::Tunnel;
        // A confirmed ssl tunnel always flags, whatever the state.
        assert!(shows_tls(&svc(
            443,
            "open",
            Some("http"),
            Some(Tunnel::Ssl)
        )));
        // An open port whose name says TLS flags (it was probed).
        assert!(shows_tls(&svc(443, "open", Some("https"), None)));
        assert!(shows_tls(&svc(443, "open", Some("ssl/http"), None)));
        // A filtered or closed port never probed is only a name guess: no
        // flag (QA-194).
        assert!(!shows_tls(&svc(8443, "filtered", Some("https-alt"), None)));
        assert!(!shows_tls(&svc(8443, "closed", Some("https"), None)));
        // A plain service never flags.
        assert!(!shows_tls(&svc(80, "open", Some("http"), None)));
    }

    #[test]
    fn states_split_on_bars() {
        assert!(state_has("open|filtered", "open"));
        assert!(state_has("open|filtered", "filtered"));
        assert!(!state_has("unfiltered", "filtered"));
        assert!(state_has("Closed", "closed"));
    }

    #[test]
    fn stamp_is_utc_date_and_minutes() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_793_527_200);
        assert_eq!(stamp(t), "2026-11-01 10:00");
    }

    fn record(name: &str, counts: ImportCounts) -> ImportRecord {
        ImportRecord {
            skipped_origins: Vec::new(),
            id: ImportId(1),
            file_name: name.to_owned(),
            sha256: [0; 32],
            format: ImportFormat::NmapXml,
            scanner_version: None,
            nmap_args: None,
            started: None,
            imported_at: UNIX_EPOCH,
            counts,
        }
    }

    /// Every toast fits the 44-cell budget (with its glyph) at its
    /// widest, and none carries a raw control character.
    #[test]
    fn import_toasts_fit_and_are_escaped() {
        let wide = ImportCounts {
            hosts_new: 65_536,
            hosts_updated: 65_536,
            hosts_skipped: 9,
            services_new: 4_000_000,
            services_updated: 4_000_000,
            services_seen: 4_000_000,
            hosts_down: 9,
            hosts_unaddressed: 9,
            hosts_zoned: 9,
            ports_skipped: 4_000_000,
            ..ImportCounts::default()
        };
        let hostile = "a\u{1b}]52;c;aGk=\u{7}-very-long-scan-file-name.xml";
        for t in [
            imported_toast(&record(hostile, wide)),
            imported_toast(&record("s.xml", ImportCounts::default())),
            duplicate_toast(&record(hostile, wide)),
            refused_toast("no such file · /tmp/\u{1b}[2Jx/y/z/very/long/path/scan.xml"),
            refused_toast(
                "not an nmap scan file · hexe reads nmap XML (-oX) or grepable (-oG) output",
            ),
        ] {
            assert!(columns::cells(&t) <= TOAST_ROOM, "{t:?}");
            assert!(!t.chars().any(is_hidden_char), "{t:?}");
        }
        let some = ImportCounts {
            hosts_new: 1,
            services_updated: 2,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("s2.xml", some)),
            "Imported s2.xml · 1 new host · 2 updated"
        );
        // Too long with the name: it gives way, then the updates.
        assert_eq!(
            imported_toast(&record("a-long-scan-name.xml", some)),
            "Imported · 1 new host · 2 updated"
        );
        assert_eq!(
            imported_toast(&record(
                "s.xml",
                ImportCounts {
                    hosts_new: 12,
                    services_new: 345,
                    services_updated: 678,
                    ..ImportCounts::default()
                }
            )),
            "Imported · 12 new hosts · 345 new services"
        );
        // QA-193: a big import keeps hosts and services apart.
        let big = ImportCounts {
            hosts_new: 5000,
            services_new: 5000,
            services_seen: 5000,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("s.xml", big)),
            "Imported · +5000 hosts · +5000 services"
        );
        let wide_new = ImportCounts {
            ports_skipped: 0,
            hosts_unaddressed: 0,
            hosts_zoned: 0,
            ..wide
        };
        assert_eq!(
            imported_toast(&record("s.xml", wide_new)),
            "Imported +65536 hosts +4000000 services"
        );
        assert_eq!(
            duplicate_toast(&record("scan1.xml", wide)),
            "Already imported · scan1.xml"
        );
        // QA-184: the prompt gets the whole reason, the toast its head.
        let long = "the scan file ends early · nmap was stopped before it finished? Re-run it, or import its -oG file · nothing was imported";
        assert_eq!(
            refused_line(long),
            "The scan file ends early · nmap was stopped before it finished? Re-run it, or import its -oG file · nothing was imported"
        );
        assert_eq!(
            refused_toast(long),
            "Not imported · the scan file ends early"
        );
        assert_eq!(
            refused_line("no such file · /x\u{7}"),
            "No such file · /x\\x07"
        );
    }

    /// QA-190: what was skipped, and a scan with no host up, are said.
    #[test]
    fn import_toasts_say_what_was_skipped() {
        let ports = ImportCounts {
            hosts_new: 1,
            services_new: 5,
            services_seen: 5,
            ports_skipped: 2,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("s.xml", ports)),
            "Imported +1 host +5 services · 2 skipped"
        );
        let few = ImportCounts {
            services_updated: 1,
            services_seen: 1,
            hosts_updated: 1,
            ports_skipped: 2,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("s.xml", few)),
            "Imported · 1 updated · 2 ports skipped"
        );
        let down = ImportCounts {
            hosts_skipped: 2,
            hosts_down: 2,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("d.xml", down)),
            "Imported · 0 hosts up · nothing changed"
        );
        assert_eq!(counts_text(&down), "0 hosts up · nothing changed");
        let hosts = ImportCounts {
            hosts_new: 1,
            services_new: 1,
            services_seen: 1,
            hosts_skipped: 2,
            hosts_unaddressed: 1,
            hosts_zoned: 1,
            ..ImportCounts::default()
        };
        assert_eq!(
            imported_toast(&record("h.xml", hosts)),
            "Imported +1 host +1 service · 2 skipped"
        );
        assert_eq!(
            skipped_lines(&hosts),
            [
                "1 host skipped (no usable address or name)",
                "1 host skipped (zoned link-local IPv6, e.g. fe80::1%eth0)",
            ]
        );
        assert!(skipped_lines(&ImportCounts::default()).is_empty());
    }

    /// L1: the job import toast phrases (no `… in Target`: it never fit).
    #[test]
    fn job_import_toasts() {
        use crate::toast::ToastLevel;
        use hexe_core::assets::ImportOutcome;
        let c = ImportCounts {
            hosts_new: 2,
            services_new: 9,
            services_seen: 9,
            ..ImportCounts::default()
        };
        let ok = |c| JobImport::of(&Ok(ImportOutcome::Imported(record("job #3 nmap", c))));
        let (p, level) = job_import_phrases(&ok(c));
        assert_eq!(level, ToastLevel::Success);
        assert_eq!(p[0], "done · 2 new hosts · 9 services");
        assert!(!p.iter().any(|t| t.contains("in Target")), "{p:?}");
        let again = ImportCounts {
            hosts_updated: 1,
            services_seen: 3,
            ..ImportCounts::default()
        };
        assert_eq!(
            job_import_phrases(&ok(again)).0[0],
            "done · 1 host · 3 services"
        );
        assert_eq!(
            job_import_phrases(&ok(ImportCounts::default())).0[0],
            "done · 0 hosts up · nothing to add"
        );
        let dup = JobImport::of(&Ok(ImportOutcome::Duplicate(record("x", c))));
        assert_eq!(
            job_import_phrases(&dup),
            (
                vec!["done · same output as before".to_owned()],
                ToastLevel::Info
            )
        );
        let refused = JobImport::of(&Err("nmap \u{1b}[2J wrote no XML · x".into()));
        let (p, level) = job_import_phrases(&refused);
        assert_eq!(level, ToastLevel::Warn);
        assert_eq!(
            p,
            [
                "not imported · nmap \\x1b[2J wrote no XML",
                // The shorter fallback keeps the name and the key when the
                // reason will not fit (L1/L4).
                "not imported"
            ]
        );
        assert!(!p.iter().any(|t| t.chars().any(is_hidden_char)));
    }

    /// L1 must-fix 1: the Jobs › Results head, in full and escaped.
    #[test]
    fn job_import_heads() {
        use hexe_core::assets::ImportOutcome;
        let c = ImportCounts {
            hosts_new: 2,
            services_new: 9,
            services_seen: 9,
            ..ImportCounts::default()
        };
        let ok = JobImport::of(&Ok(ImportOutcome::Imported(record("job #4 nmap", c))));
        assert_eq!(
            job_import_head(&ok),
            (
                "Imported into Map › surface as job #4 nmap · 2 new hosts · 9 services".to_owned(),
                JobImportTone::Ok
            )
        );
        let dup = JobImport::of(&Ok(ImportOutcome::Duplicate(record("job #2 nmap", c))));
        assert_eq!(
            job_import_head(&dup),
            (
                "Same output as an earlier import · nothing changed".to_owned(),
                JobImportTone::Muted
            )
        );
        let refused = JobImport::of(&Err(
            "the scan file ends early · nmap was stopped\u{1b}[2J · nothing was imported".into(),
        ));
        let (text, tone) = job_import_head(&refused);
        assert_eq!(tone, JobImportTone::Warn);
        assert_eq!(
            text,
            "Not imported · the scan file ends early · nmap was stopped\\x1b[2J · nothing was imported"
        );
    }

    /// L4 must-fix 2: every wrong-file advice fits a toast without `…`,
    /// its leading `this is ` dropped (`Not imported · nmap's normal
    /// output`), for a file import and an nmap job alike.
    #[test]
    fn every_sniff_advice_toast_fits_uncut() {
        use hexe_core::assets::sniff::Sniffed;
        for s in [
            Sniffed::NmapNormal,
            Sniffed::ApiDescription,
            Sniffed::Json,
            Sniffed::Utf32,
            Sniffed::Empty,
            Sniffed::Binary,
            Sniffed::Unknown,
        ] {
            let advice = s.advice().unwrap_or_default();
            let t = refused_toast(advice);
            assert!(!t.contains('…'), "{s:?}: {t}");
            assert!(columns::cells(&t) <= TOAST_ROOM, "{s:?}: {t}");
            assert!(!t.contains("this is"), "{s:?}: {t}");
        }
        assert_eq!(
            refused_toast(Sniffed::NmapNormal.advice().unwrap_or_default()),
            "Not imported · nmap's normal output"
        );
    }
}
