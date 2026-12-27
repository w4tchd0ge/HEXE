//! `nxc smb <host> --share=<S> --dir=<path>` output as a
//! [`Listing`](crate::rtree::Listing) (Map sources, `MAP-SRC`).
//!
//! Written against NetExec's source (`nxc/protocols/smb.py`, `main` on
//! 2026-12-21); nxc was not installed on the build machine, so **no line
//! of this was checked against a live run** (`docs/arch/remote-tree.md`).
//! nxc prints, per entry:
//!
//! ```text
//! SMB  10.20.0.15  445  FS01  Perms    File Size      Date                          File Path
//! SMB  10.20.0.15  445  FS01  -----    ---------      ----                          ---------
//! SMB  10.20.0.15  445  FS01  dr--     0              Mon Dec 14 02:00:11 2026      Backups\2026
//! SMB  10.20.0.15  445  FS01  fr--     48234496       Mon Dec 14 02:00:09 2026      Backups\ERP.bak
//! ```
//!
//! `d`/`f`, then `rw-` or `r--` (nxc's reading of the read-only
//! attribute, not a permission: not kept), the size, the time as Python's
//! `ctime()` in the local zone of the machine that ran nxc (HEXE runs it
//! with `TZ=UTC`), and `ntpath.join(<dir>, <name>)`. A failed listing is
//! one `[-] … STATUS_…` line.
//!
//! The server shapes every name, so:
//!
//! - only lines with the run's own `SMB <host> <port>` prefix are read,
//!   and every row belongs to the directory HEXE asked for, never to one
//!   the output names;
//! - a row whose path is not `<asked dir>\<one segment>` is refused and
//!   counted (a name with a separator or a drive letter makes one, and so
//!   does a newline in a name: the forged second line can at most add a
//!   sibling in the directory asked for);
//! - `.` and `..` are skipped; ANSI sequences are removed; a name with a
//!   control character, an empty or an overlong one is refused; rows over
//!   the cap are cut. Anything refused or cut makes the listing
//!   [`Outcome::Partial`], so nothing is marked gone because of it;
//! - a line inside the table that is no row of this run (what follows a
//!   line break in a name) makes the listing partial too: only output HEXE
//!   understood whole may mark an entry gone;
//! - no table and no error line is a failed listing, never an empty
//!   folder;
//! - trailing spaces of a name are lost (the path is nxc's padded last
//!   column). A recorded limit.

use super::command::CommandSpec;
use super::discovery::Discovery;
use super::error::ToolError;
use super::nxc::{split_prefix, split_prefix_for, strip_ansi};
use super::target::ToolTarget;
use super::{HostOs, Tool, ToolOptions, ToolResult};
use crate::rtree::{valid_segment, Entry, EntryKind, Filed, Listing, Outcome, RootKind};

/// The tool name stored with a listing.
pub const NXC_DIR_TOOL: &str = "nxc --dir";

/// The caps of one listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NxcDirLimits {
    /// Output over this is refused.
    pub max_bytes: usize,
    /// Most lines read.
    pub max_lines: usize,
    /// Rows over this are cut (the listing is partial).
    pub max_entries: usize,
    /// A name over this many bytes is refused.
    pub max_name: usize,
}

impl Default for NxcDirLimits {
    fn default() -> Self {
        Self {
            max_bytes: 8 << 20,
            max_lines: 200_000,
            max_entries: crate::rtree::store::MAX_CHILDREN,
            max_name: crate::rtree::MAX_NAME,
        }
    }
}

/// What HEXE asked nxc for: the rows are held against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxcDir {
    /// The address nxc was given (its second column).
    pub host: String,
    /// The port.
    pub port: u16,
    /// The share.
    pub share: String,
    /// The directory, as segments (empty: the share's top).
    pub dir: Vec<String>,
    /// Who the run logs in as (`null`, `guest`, `domain\user`).
    pub identity: Option<String>,
}

/// `STATUS_…` codes that mean "you may not", as opposed to "it broke".
fn denied(status: &str) -> bool {
    [
        "ACCESS_DENIED",
        "LOGON_FAILURE",
        "ACCOUNT_DISABLED",
        "ACCOUNT_LOCKED_OUT",
        "ACCOUNT_RESTRICTION",
        "PASSWORD_EXPIRED",
        "BAD_NETWORK_NAME",
        "NETWORK_ACCESS_DENIED",
    ]
    .iter()
    .any(|s| status.contains(s))
}

/// The `STATUS_…` code of a `[-]` line (upper-case letters, digits and
/// `_` only, at most 64 bytes), if it has one.
pub(crate) fn fail_status(msg: &str) -> Option<&str> {
    msg.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .rev()
        .find(|t| {
            t.starts_with("STATUS_")
                && t.len() <= 64
                && t.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// `Mon Dec 14 02:00:11 2026` (five tokens) as Unix seconds, read as UTC.
fn ctime(tokens: &[&str]) -> Option<i64> {
    let [_, mon, day, clock, year] = tokens else {
        return None;
    };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m = i64::try_from(MONTHS.iter().position(|x| x == mon)?).ok()? + 1;
    let digits = |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(day) || !digits(year) {
        return None;
    }
    let d: i64 = day.parse().ok().filter(|d| (1..=31).contains(d))?;
    let y: i64 = year.parse().ok().filter(|y| (1601..=9999).contains(y))?;
    let mut hms = clock.split(':').map(|p| {
        (p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<i64>().ok())
            .flatten()
    });
    let (h, mi, s) = (hms.next()??, hms.next()??, hms.next()??);
    if hms.next().is_some() || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from civil (the usual era arithmetic).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60 + s)
}

/// What one line of the table is.
enum Row {
    /// Not a row at all.
    No,
    /// `.` or `..`.
    Skip,
    /// A row HEXE will not take.
    Refused,
    /// An entry.
    Entry(Entry),
}

/// The width nxc pads the date to; the path starts right after it.
const DATE_WIDTH: usize = 30;

fn row(msg: &str, prefix: &str, max_name: usize) -> Row {
    let kind = match msg.as_bytes().first() {
        Some(b'd') => EntryKind::Dir,
        Some(b'f') => EntryKind::File,
        _ => return Row::No,
    };
    let Some(perms_end) = msg.find(char::is_whitespace) else {
        return Row::No;
    };
    if !matches!(msg.get(1..perms_end), Some("rw-" | "r--")) {
        return Row::No;
    }
    // From here on it reads like a row: what does not fit is refused.
    let after_perms = msg.get(perms_end..).unwrap_or_default();
    let size_at = perms_end + (after_perms.len() - after_perms.trim_start().len());
    let rest = msg.get(size_at..).unwrap_or_default();
    let size_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let size_tok = rest.get(..size_end).unwrap_or_default();
    let size_ok = !size_tok.is_empty() && size_tok.bytes().all(|b| b.is_ascii_digit());
    let Some(size) = size_ok.then(|| size_tok.parse::<u64>().ok()).flatten() else {
        return Row::Refused;
    };
    let after_size = rest.get(size_end..).unwrap_or_default();
    let date_at = size_at + size_end + (after_size.len() - after_size.trim_start().len());
    let date_part = msg.get(date_at..).unwrap_or_default();
    // The date is five tokens; the path is what follows nxc's padding (a
    // name may start with spaces), or the rest when the line is short.
    let tokens: Vec<&str> = date_part.split_whitespace().take(5).collect();
    let mtime = ctime(&tokens);
    let path = match date_part.get(DATE_WIDTH..) {
        Some(p) if mtime.is_some() && date_part.is_char_boundary(DATE_WIDTH) => p,
        _ => {
            let mut r = date_part;
            for _ in 0..5 {
                let end = r.find(char::is_whitespace).unwrap_or(r.len());
                r = r.get(end..).unwrap_or_default().trim_start();
            }
            r
        }
    };
    let path = path.trim_end();
    let name = if prefix.is_empty() {
        path
    } else {
        match path.strip_prefix(prefix).and_then(|r| r.strip_prefix('\\')) {
            Some(n) => n,
            None => return Row::Refused,
        }
    };
    if name == "." || name == ".." {
        return Row::Skip;
    }
    if !valid_segment(name, max_name) {
        return Row::Refused;
    }
    Row::Entry(Entry {
        name: name.to_owned(),
        kind,
        size: Some(size),
        mtime,
    })
}

/// Parses one `--dir` run's output for the directory `ask` names. An
/// error only for output over the byte cap; every other failure is a
/// listing with [`Outcome::Denied`] or [`Outcome::Error`], so the store
/// can say on the folder why it has no children.
pub fn parse_nxc_dir(
    output: &[u8],
    ask: &NxcDir,
    limits: &NxcDirLimits,
) -> Result<Listing, ToolError> {
    if output.len() > limits.max_bytes {
        return Err(ToolError::parse(
            "nxc",
            format!("output is larger than {} bytes", limits.max_bytes),
        ));
    }
    let text = String::from_utf8_lossy(output);
    let prefix = ask.dir.join("\\");
    let mut out = Listing {
        dir: ask.dir.clone(),
        tool: NXC_DIR_TOOL.to_owned(),
        identity: ask.identity.clone(),
        ..Listing::default()
    };
    let mut table = false;
    let mut cut = false;
    let mut seen = std::collections::HashSet::new();
    for (n, raw) in text.split('\n').enumerate() {
        if n >= limits.max_lines {
            cut = true;
            break;
        }
        let line = strip_ansi(raw.trim_end_matches('\r'));
        let ours = split_prefix(&line).filter(|p| p.host == ask.host && p.port == ask.port);
        let Some(p) = ours else {
            // RT4: inside the table every line is one of nxc's own rows.
            // Any other is the rest of a name with a line break.
            cut |= table && !line.trim().is_empty();
            continue;
        };
        let msg = p.msg;
        if msg.starts_with("[-]") {
            // A failure of the login or of the listing; nxc's other `[-]`
            // notes (a missing optional service) say nothing about it.
            let status = fail_status(msg);
            if out.error.is_none() && (status.is_some() || msg.contains("Error enumerating")) {
                out.error = Some(status.unwrap_or("error").to_owned());
            }
            continue;
        }
        if msg.starts_with('[') {
            continue;
        }
        if msg.starts_with("Perms") && msg.contains("File Path") {
            table = true;
            continue;
        }
        if !table || msg.starts_with("---") {
            continue;
        }
        match row(msg, &prefix, limits.max_name) {
            Row::Skip => {}
            Row::No => cut = true,
            Row::Refused => out.refused = out.refused.saturating_add(1),
            Row::Entry(e) => {
                if out.entries.len() >= limits.max_entries {
                    cut = true;
                } else if seen.insert(RootKind::SmbShare.fold(&e.name)) {
                    out.entries.push(e);
                } else {
                    out.refused = out.refused.saturating_add(1);
                }
            }
        }
    }
    out.outcome = match (&out.error, table) {
        (Some(e), false) if denied(e) => Outcome::Denied,
        (Some(_), false) => Outcome::Error,
        (None, false) => {
            out.error = Some("no listing in the output".to_owned());
            Outcome::Error
        }
        (_, true) if cut || out.refused > 0 || out.error.is_some() => Outcome::Partial,
        (_, true) => Outcome::Complete,
    };
    if !out.outcome.listed() {
        out.entries.clear();
    }
    Ok(out)
}

impl Tool for NxcDir {
    fn id(&self) -> &str {
        "nxc"
    }

    fn display_name(&self) -> &str {
        "NetExec"
    }

    fn binary(&self) -> &str {
        "nxc"
    }

    fn install_hint(&self, os: HostOs) -> String {
        super::Nxc.install_hint(os)
    }

    fn command(&self, _: &ToolTarget, _: &ToolOptions) -> Result<CommandSpec, ToolError> {
        // The command is built with the scope check and the browse grant
        // (`rtree::browse`), never from a bare target.
        Err(ToolError::parse(
            "nxc",
            "a folder listing is started from the Map",
        ))
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        let listing = parse_nxc_dir(output, self, &NxcDirLimits::default())?;
        Ok(ToolResult::Listing(Box::new(Filed {
            host: self.host.clone(),
            port: self.port,
            tree: RootKind::SmbShare,
            root: self.share.clone(),
            listing,
        })))
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        match result {
            ToolResult::Listing(f) => vec![Discovery::RemoteListing(f.clone())],
            _ => Vec::new(),
        }
    }
}

/// The last `[-]` line of nxc's `proto` output for `host:port` that `keep`
/// takes, in words: its `STATUS_…` code, else (NFS, FTP) its text, cut.
fn last_failure(
    output: &[u8],
    proto: &str,
    (host, port): (&str, u16),
    keep: impl Fn(&str) -> bool,
) -> Option<String> {
    let tail = output.len().saturating_sub(1 << 20);
    let text = String::from_utf8_lossy(output.get(tail..).unwrap_or_default());
    let found = text.lines().rev().take(10_000).find_map(|raw| {
        let line = strip_ansi(raw.trim_end_matches('\r'));
        let p = split_prefix_for(&line, proto)?;
        // An NFS line carries the port nxc ended on, not the row's.
        let ours = p.host == host && (p.port == port || proto == "nfs");
        let msg = p.msg.strip_prefix("[-]").filter(|m| ours && keep(m))?;
        Some(match fail_status(msg) {
            Some(s) => s.to_owned(),
            None if proto == "smb" => "error".to_owned(),
            None => msg
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect(),
        })
    });
    found
}

/// Why a download run did not produce its file, read from nxc's `proto`
/// output for `host:port`: its last `[-]` line.
pub fn nxc_get_failure(output: &[u8], proto: &str, host: &str, port: u16) -> Option<String> {
    last_failure(output, proto, (host, port), |_| true)
}

/// Why the transfer of a file broke off, when nxc said so although it left
/// a file: a `[-]` line with a status or that speaks of an error (its other
/// `[-]` notes say nothing about the transfer).
pub fn nxc_transfer_failure(output: &[u8], proto: &str, host: &str, port: u16) -> Option<String> {
    last_failure(output, proto, (host, port), |m| {
        let low = m.to_ascii_lowercase();
        fail_status(m).is_some() || low.contains("error") || low.contains("fail")
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    const HOST: &str = "127.0.0.3";

    fn ask(dir: &[&str]) -> NxcDir {
        NxcDir {
            host: HOST.to_owned(),
            port: 445,
            share: "Finance$".to_owned(),
            dir: dir.iter().map(|s| (*s).to_owned()).collect(),
            identity: Some("corp\\svc_backup".to_owned()),
        }
    }

    fn pfx(host: &str) -> String {
        format!("SMB         {host:<15} 445    FS01             ")
    }

    /// One row the way nxc prints it (`smb.py`, `dir`).
    fn nxc_row(dir: &[&str], e: &Entry, date: &str) -> String {
        let mut path = dir.join("\\");
        if !path.is_empty() {
            path.push('\\');
        }
        path.push_str(&e.name);
        format!(
            "{}{}{:<8}{:<15}{:<30}{:<45}",
            pfx(HOST),
            if e.kind == EntryKind::Dir { 'd' } else { 'f' },
            "r--",
            e.size.unwrap_or(0),
            date,
            path
        )
    }

    fn table(dir: &[&str], rows: &[String]) -> Vec<u8> {
        let mut out = vec![
            format!("{}[+] corp.localhost\\svc_backup:<redacted>", pfx(HOST)),
            format!(
                "{}{:<9}{:<15}{:<30}{:<45}",
                pfx(HOST),
                "Perms",
                "File Size",
                "Date",
                "File Path"
            ),
            format!(
                "{}{:<9}{:<15}{:<30}{:<45}",
                pfx(HOST),
                "-----",
                "---------",
                "----",
                "---------"
            ),
        ];
        let dot = |n: &str| Entry {
            name: n.to_owned(),
            kind: EntryKind::Dir,
            size: Some(0),
            mtime: None,
        };
        out.push(nxc_row(dir, &dot("."), "Fri Dec 18 16:02:05 2026"));
        out.push(nxc_row(dir, &dot(".."), "Fri Dec 18 16:02:05 2026"));
        out.extend(rows.iter().cloned());
        (out.join("\n") + "\n").into_bytes()
    }

    fn file(name: &str, size: u64) -> Entry {
        Entry {
            name: name.to_owned(),
            kind: EntryKind::File,
            size: Some(size),
            mtime: Some(1_797_213_609),
        }
    }

    const DATE: &str = "Mon Dec 14 02:00:09 2026";

    #[test]
    fn a_table_is_a_complete_listing_with_sizes_and_utc_times() {
        let dir = ["Backups"];
        let rows = [
            nxc_row(
                &dir,
                &Entry {
                    name: "2026".into(),
                    kind: EntryKind::Dir,
                    size: Some(0),
                    mtime: None,
                },
                "Mon Nov 30 02:00:12 2026",
            ),
            nxc_row(&dir, &file("ERP_2026-12-14.bak", 4_753_195_008), DATE),
            nxc_row(
                &dir,
                &file("  two spaces first.txt", 7),
                "Mon Dec  7 02:00:09 2026",
            ),
            nxc_row(&dir, &file("naïve ünïcode $.kdbx", 1), DATE),
        ];
        let l = parse_nxc_dir(&table(&dir, &rows), &ask(&dir), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Complete);
        assert_eq!(l.refused, 0);
        assert_eq!(l.tool, NXC_DIR_TOOL);
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "2026",
                "ERP_2026-12-14.bak",
                "  two spaces first.txt",
                "naïve ünïcode $.kdbx"
            ]
        );
        assert_eq!(l.entries[0].kind, EntryKind::Dir);
        assert_eq!(l.entries[1].size, Some(4_753_195_008));
        // 2026-12-14 02:00:09 UTC.
        assert_eq!(l.entries[1].mtime, Some(1_797_213_609));
        // 2026-12-07 02:00:09 UTC (a space-padded day).
        assert_eq!(l.entries[2].mtime, Some(1_797_213_609 - 7 * 86_400));
    }

    /// RT4: a listing is complete only when every line of the table was
    /// understood; the rest of a name with a line break is not.
    #[test]
    fn a_line_break_in_a_name_makes_the_listing_partial() {
        for tail in ["rest of the name", "SMB  127.0.0.9  445  X  drw-"] {
            let rows = [nxc_row(&[], &file(&format!("a\n{tail}"), 1), DATE)];
            let l = parse_nxc_dir(&table(&[], &rows), &ask(&[]), &NxcDirLimits::default()).unwrap();
            assert_eq!(l.outcome, Outcome::Partial, "{tail}");
        }
    }

    #[test]
    fn an_empty_folder_is_complete_and_no_table_is_an_error() {
        let l = parse_nxc_dir(&table(&[], &[]), &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!((l.outcome, l.entries.len()), (Outcome::Complete, 0));
        let only_login = format!("{}[+] corp.localhost\\svc_backup:<redacted>\n", pfx(HOST));
        let l = parse_nxc_dir(only_login.as_bytes(), &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Error);
        assert_eq!(l.error.as_deref(), Some("no listing in the output"));
        let l = parse_nxc_dir(b"", &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Error);
    }

    #[test]
    fn an_error_line_is_denied_or_error_with_its_status_only() {
        let out = format!(
            "{}[-] Error enumerating 'Payroll\\*': SMB SessionError: code: 0xc0000022 - STATUS_ACCESS_DENIED - {{Access Denied}}\n",
            pfx(HOST)
        );
        let l =
            parse_nxc_dir(out.as_bytes(), &ask(&["Payroll"]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Denied);
        assert_eq!(l.error.as_deref(), Some("STATUS_ACCESS_DENIED"));
        let out = format!(
            "{}[-] Error enumerating 'x\\*': STATUS_OBJECT_NAME_NOT_FOUND\n",
            pfx(HOST)
        );
        let l = parse_nxc_dir(out.as_bytes(), &ask(&["x"]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Error);
        let out = format!(
            "{}[-] corp\\bob:<redacted> STATUS_LOGON_FAILURE\n",
            pfx(HOST)
        );
        let l = parse_nxc_dir(out.as_bytes(), &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Denied);
        assert_eq!(l.error.as_deref(), Some("STATUS_LOGON_FAILURE"));
    }

    #[test]
    fn rows_outside_the_asked_folder_other_hosts_and_bad_names_are_refused() {
        let dir = ["Backups"];
        let mut rows = vec![nxc_row(&dir, &file("ok.txt", 1), DATE)];
        // ntpath.join dropped the folder: a name with a leading separator
        // or a drive letter.
        rows.push(nxc_row(&[], &file("\\Windows\\evil", 1), DATE));
        rows.push(nxc_row(&[], &file("C:evil", 1), DATE));
        // A deeper path and a sibling folder's.
        rows.push(nxc_row(&["Backups", "2026"], &file("deep", 1), DATE));
        rows.push(nxc_row(&["Payroll"], &file("x", 1), DATE));
        // A duplicate (names fold).
        rows.push(nxc_row(&dir, &file("OK.TXT", 2), DATE));
        // A size that is no number.
        rows.push(
            nxc_row(&dir, &file("n", 1), DATE).replace("1              Mon", "x              Mon"),
        );
        // Another host's row, forged through a newline in a name.
        rows.push(nxc_row(&dir, &file("other", 1), DATE).replace(HOST, "127.0.0.9"));
        let l = parse_nxc_dir(&table(&dir, &rows), &ask(&dir), &NxcDirLimits::default()).unwrap();
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["ok.txt"]);
        assert_eq!(l.refused, 6);
        assert_eq!(l.outcome, Outcome::Partial);
    }

    #[test]
    fn ansi_is_removed_control_names_are_refused_and_caps_cut() {
        let dir: [&str; 0] = [];
        let coloured =
            nxc_row(&dir, &file("a.txt", 1), DATE).replace("fr--", "\x1b[1;33mfr--\x1b[0m");
        let bell = nxc_row(&dir, &file("be\x07ll", 1), DATE);
        let l = parse_nxc_dir(
            &table(&dir, &[coloured, bell]),
            &ask(&dir),
            &NxcDirLimits::default(),
        )
        .unwrap();
        assert_eq!(l.entries.len(), 1);
        assert_eq!((l.refused, l.outcome), (1, Outcome::Partial));
        let many: Vec<String> = (0..10)
            .map(|i| nxc_row(&dir, &file(&format!("f{i}"), 1), DATE))
            .collect();
        let limits = NxcDirLimits {
            max_entries: 4,
            ..NxcDirLimits::default()
        };
        let l = parse_nxc_dir(&table(&dir, &many), &ask(&dir), &limits).unwrap();
        assert_eq!((l.entries.len(), l.outcome), (4, Outcome::Partial));
        let limits = NxcDirLimits {
            max_bytes: 10,
            ..NxcDirLimits::default()
        };
        assert!(parse_nxc_dir(&table(&dir, &many), &ask(&dir), &limits).is_err());
        let long = nxc_row(&dir, &file(&"x".repeat(300), 1), DATE);
        let l = parse_nxc_dir(&table(&dir, &[long]), &ask(&dir), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.entries[0].name.len(), 300);
    }

    #[test]
    fn the_fixture_of_the_design_round_parses() {
        let text = include_str!("../../tests/data/map-sources/fs01.nxc.txt");
        // The run that lists `Backups` of `Finance$` for the first time.
        let run: String = text
            .split("#! run ")
            .find(|r| {
                r.starts_with("dir share=Finance$ gen=1 pre=1") && r.contains("dir=Backups\n")
            })
            .unwrap()
            .lines()
            .skip(1)
            .map(|l| format!("{l}\n"))
            .collect();
        let l =
            parse_nxc_dir(run.as_bytes(), &ask(&["Backups"]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Complete);
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "2025",
                "2026",
                "ERP_2026-12-07.bak",
                "ERP_2026-12-14.bak",
                "finance-vault.kdbx",
                "restore-notes.txt"
            ]
        );
    }

    #[test]
    fn a_get_failure_names_the_status_of_our_host_only() {
        let out = format!(
            "{}[-] Error writing file \"a\" from share \"S\": STATUS_SHARING_VIOLATION\n{}[-] x STATUS_OTHER\n",
            pfx(HOST),
            pfx("127.0.0.9")
        );
        assert_eq!(
            nxc_get_failure(out.as_bytes(), "smb", HOST, 445).as_deref(),
            Some("STATUS_SHARING_VIOLATION")
        );
        assert_eq!(nxc_get_failure(b"", "smb", HOST, 445), None);
        // RT3: each protocol's own lines; NFS prints another port.
        let ftp = "FTP  127.0.0.3  21  h  [-] Failed to download the file. Response: 426\n";
        assert_eq!(
            nxc_transfer_failure(ftp.as_bytes(), "ftp", HOST, 21).as_deref(),
            Some("Failed to download the file. Response: 426")
        );
        assert_eq!(nxc_transfer_failure(ftp.as_bytes(), "smb", HOST, 21), None);
        let nfs = "NFS  127.0.0.3  111  h  [-] Error: NFS3ERR_IO\n";
        assert!(nxc_transfer_failure(nfs.as_bytes(), "nfs", HOST, 2049).is_some());
        let note = "SMB  127.0.0.3  445  h  [-] no SMBv1 here\n";
        assert_eq!(
            nxc_transfer_failure(note.as_bytes(), "smb", HOST, 445),
            None
        );
    }

    /// Names a server may use: spaces, Unicode, `$`, leading dots; no
    /// separator, no control character, no trailing space (lost in nxc's
    /// padding).
    fn name() -> impl Strategy<Value = String> {
        "[a-zA-Z0-9 ._$()äöüé漢字-]{1,40}".prop_filter("one segment nxc prints back", |n| {
            valid_segment(n, 1024) && !n.ends_with(' ')
        })
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic_and_stay_within_the_caps(
            bytes in proptest::collection::vec(any::<u8>(), 0..2048),
            dir in proptest::collection::vec("[a-z]{1,4}", 0..3),
        ) {
            let dir: Vec<&str> = dir.iter().map(String::as_str).collect();
            let limits = NxcDirLimits { max_entries: 8, max_name: 16, ..NxcDirLimits::default() };
            // Alone, and spliced into a valid table.
            let mut spliced = table(&dir, &[nxc_row(&dir, &file("a", 1), DATE)]);
            spliced.extend_from_slice(&bytes);
            spliced.extend_from_slice(nxc_row(&dir, &file("b", 1), DATE).as_bytes());
            for input in [bytes.clone(), spliced] {
                let l = parse_nxc_dir(&input, &ask(&dir), &limits).unwrap();
                prop_assert!(l.entries.len() <= 8);
                for e in &l.entries {
                    prop_assert!(valid_segment(&e.name, 16), "{:?}", e.name);
                }
                if l.refused > 0 {
                    prop_assert_ne!(l.outcome, Outcome::Complete);
                }
                if !l.outcome.listed() {
                    prop_assert!(l.entries.is_empty());
                }
            }
        }

        #[test]
        fn what_nxc_prints_parses_back(
            dir in proptest::collection::vec(name(), 0..3),
            entries in proptest::collection::btree_map(name(), (any::<bool>(), 0u64..1u64 << 40), 0..12),
        ) {
            let dir: Vec<&str> = dir.iter().map(String::as_str).collect();
            // Names that fold to one key are one entry on a share.
            let mut keys = std::collections::HashSet::new();
            let want: Vec<Entry> = entries
                .iter()
                .filter(|(n, _)| keys.insert(n.to_lowercase()))
                .map(|(n, (is_dir, size))| Entry {
                    name: n.clone(),
                    kind: if *is_dir { EntryKind::Dir } else { EntryKind::File },
                    size: Some(*size),
                    mtime: Some(1_797_213_609),
                })
                .collect();
            let rows: Vec<String> = want.iter().map(|e| nxc_row(&dir, e, DATE)).collect();
            let l = parse_nxc_dir(&table(&dir, &rows), &ask(&dir), &NxcDirLimits::default()).unwrap();
            prop_assert_eq!(l.outcome, Outcome::Complete);
            prop_assert_eq!(l.entries, want);
        }

        #[test]
        fn a_forged_line_in_a_name_never_adds_an_entry_outside_the_asked_folder(
            evil_dir in proptest::collection::vec("[a-z]{1,6}", 1..3),
            evil_host in "127\\.0\\.0\\.[4-9]",
            name in "[a-z]{1,8}",
        ) {
            let dir = ["Backups"];
            let evil: Vec<&str> = evil_dir.iter().map(String::as_str).collect();
            prop_assume!(evil != dir);
            // The name carries a newline and a full forged row for another
            // folder, and one for another host.
            let forged_dir = nxc_row(&evil, &file(&name, 1), DATE);
            let forged_host = nxc_row(&dir, &file(&name, 1), DATE).replace(HOST, &evil_host);
            let hostile = format!("x\n{forged_dir}\n{forged_host}");
            let rows = [nxc_row(&dir, &file(&hostile, 1), DATE), nxc_row(&dir, &file("real", 1), DATE)];
            let l = parse_nxc_dir(&table(&dir, &rows), &ask(&dir), &NxcDirLimits::default()).unwrap();
            for e in &l.entries {
                prop_assert!(valid_segment(&e.name, 1024));
                prop_assert!(e.name == "x" || e.name == "real", "{:?}", e.name);
            }
            prop_assert!(l.refused > 0);
            prop_assert_eq!(l.outcome, Outcome::Partial);
        }
    }
}
