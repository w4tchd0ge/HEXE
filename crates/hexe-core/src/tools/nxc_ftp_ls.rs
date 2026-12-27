//! `nxc ftp <host> --ls <dir>` output as a
//! [`Listing`](crate::rtree::Listing) (Map sources 2, `MAP-SRC2`).
//!
//! Written against NetExec's source (`nxc/protocols/ftp.py`, `main` on
//! 2026-12-21); nxc was not installed on the build machine, so **no line
//! of this was checked against a live run** (`docs/arch/remote-tree.md`;
//! QA entry open). nxc changes into the directory (`cwd`) and prints each
//! line of `LIST -a`, so HEXE sees the server's raw directory listing,
//! which is one of two styles:
//!
//! ```text
//! FTP  10.0.0.9  21  host  drwxr-xr-x  2 ftp ftp  4096 Dec 25 10:00 reports
//! FTP  10.0.0.9  21  host  -rw-r--r--  1 ftp ftp 51200 Dec 24  2025 notes.txt
//! ```
//! or the Windows/DOS style:
//! ```text
//! FTP  10.0.0.9  21  host  12-25-26  10:00AM       <DIR>          reports
//! FTP  10.0.0.9  21  host  12-24-25  09:14PM             51200    notes.txt
//! ```
//!
//! Both are parsed; a line that fits neither is refused and makes the
//! listing [`Outcome::Partial`]. The entry name is the tail of the line
//! (before ` -> ` for a symlink); it must be one segment. No modification
//! time is kept: the LIST styles disagree too much to read one safely (a
//! recorded limit). FTP login crosses the wire in cleartext — the confirm
//! says so — and HEXE never uploads (`--put` is not offered).

use super::discovery::Discovery;
use super::error::ToolError;
use super::nxc::{split_prefix_for, strip_ansi};
use super::nxc_dir::NxcDirLimits;
use super::target::ToolTarget;
use super::{CommandSpec, HostOs, Tool, ToolOptions, ToolResult};
use crate::rtree::{valid_segment, Entry, EntryKind, Filed, Listing, Outcome, RootKind};

/// The tool name stored with an FTP listing.
pub const NXC_FTP_LS_TOOL: &str = "nxc ftp --ls";

/// What HEXE asked nxc for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxcFtpLs {
    /// The address nxc was given.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The directory, as segments from the FTP root (empty: the login
    /// directory).
    pub dir: Vec<String>,
    /// Who logged in (`anonymous`, `user`).
    pub identity: Option<String>,
}

/// A unix `ls -l` line: `drwxr-xr-x N owner group SIZE Mon DD time name`.
/// Needs at least nine whitespace fields and a type in `d-l`.
fn unix_row(msg: &str, max_name: usize) -> Option<Entry> {
    let perms = msg.split_whitespace().next()?;
    if perms.len() != 10 {
        return None;
    }
    let kind = match perms.as_bytes()[0] {
        b'd' => EntryKind::Dir,
        b'-' => EntryKind::File,
        b'l' => EntryKind::Unknown,
        _ => return None,
    };
    if !perms
        .bytes()
        .skip(1)
        .all(|b| matches!(b, b'r' | b'w' | b'x' | b'-' | b's' | b't' | b'S' | b'T'))
    {
        return None;
    }
    // Fields: perms links owner group size month day time/year name…
    // nxc copies the server's LIST padding (space runs), so peel tokens.
    let mut r = msg;
    let mut cols = [""; 8];
    for c in &mut cols {
        let (tok, rest) = super::nxc::peel(r)?;
        *c = tok;
        r = rest;
    }
    let size = cols[4]
        .parse::<u64>()
        .ok()
        .filter(|_| kind == EntryKind::File);
    let tail = r.trim();
    // A symlink shows `name -> target`; keep the name. Any other name may
    // hold the arrow itself.
    let name = match kind {
        EntryKind::Unknown => tail.split(" -> ").next().unwrap_or(tail).trim(),
        _ => tail,
    };
    (dots(name) || valid_segment(name, max_name)).then(|| Entry {
        name: name.to_owned(),
        kind: if kind == EntryKind::Unknown {
            EntryKind::Unknown
        } else {
            kind
        },
        size,
        mtime: None,
    })
}

/// The folder itself or its parent.
fn dots(name: &str) -> bool {
    name == "." || name == ".."
}

/// A DOS directory line: `MM-DD-YY  HH:MMAM  <DIR>|SIZE  name`.
fn dos_row(msg: &str, max_name: usize) -> Option<Entry> {
    let (date, r) = super::nxc::peel(msg)?;
    // MM-DD-YY
    if date.len() != 8 || date.as_bytes()[2] != b'-' || date.as_bytes()[5] != b'-' {
        return None;
    }
    if !date
        .bytes()
        .enumerate()
        .all(|(i, b)| i == 2 || i == 5 || b.is_ascii_digit())
    {
        return None;
    }
    let (time, r) = super::nxc::peel(r)?;
    if !(time.ends_with("AM") || time.ends_with("PM")) {
        return None;
    }
    let (third, name_rest) = super::nxc::peel(r)?;
    let (kind, size) = if third == "<DIR>" {
        (EntryKind::Dir, None)
    } else if let Ok(n) = third.parse::<u64>() {
        (EntryKind::File, Some(n))
    } else {
        return None;
    };
    let name = name_rest.trim();
    (dots(name) || valid_segment(name, max_name)).then(|| Entry {
        name: name.to_owned(),
        kind,
        size,
        mtime: None,
    })
}

/// FTP response codes that mean "you may not".
fn ftp_denied(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("530")
        || m.contains("550")
        || m.contains("permission denied")
        || m.contains("not logged in")
        || m.contains("login incorrect")
}

/// Parses one `nxc ftp --ls` run.
pub fn parse_nxc_ftp_ls(
    output: &[u8],
    ask: &NxcFtpLs,
    limits: &NxcDirLimits,
) -> Result<Listing, ToolError> {
    if output.len() > limits.max_bytes {
        return Err(ToolError::parse(
            "nxc",
            format!("output is larger than {} bytes", limits.max_bytes),
        ));
    }
    let text = String::from_utf8_lossy(output);
    let mut out = Listing {
        dir: ask.dir.clone(),
        tool: NXC_FTP_LS_TOOL.to_owned(),
        identity: ask.identity.clone(),
        ..Listing::default()
    };
    let mut listing = false;
    let mut cut = false;
    let mut seen = std::collections::HashSet::new();
    for (n, raw) in text.split('\n').enumerate() {
        if n >= limits.max_lines {
            cut = true;
            break;
        }
        let line = strip_ansi(raw.trim_end_matches('\r'));
        let ours =
            split_prefix_for(&line, "ftp").filter(|p| p.host == ask.host && p.port == ask.port);
        let Some(p) = ours else {
            // RT4: inside the list every line has nxc's prefix; any other
            // is the rest of a name with a line break.
            cut |= listing && !line.trim().is_empty();
            continue;
        };
        let msg = p.msg;
        if let Some(rest) = msg.strip_prefix("[-]") {
            if ftp_denied(rest) {
                out.error = Some(rest.trim().to_owned());
            }
            continue;
        }
        // The display line `[*] Directory Listing[ for <path>]` opens the
        // list (nxc's `logger.display` puts `[*]` before it; the real-app
        // run with a fixture in that shape found the marker unread).
        let shown = msg.strip_prefix("[*]").map_or(msg, str::trim_start);
        if shown.starts_with("Directory Listing") {
            listing = true;
            continue;
        }
        if msg.starts_with('[') {
            continue;
        }
        if !listing {
            continue;
        }
        match unix_row(msg, limits.max_name).or_else(|| dos_row(msg, limits.max_name)) {
            // `LIST -a` names the folder itself and its parent: not
            // entries, and not rows that were refused (the real-app run
            // showed every top folder as "not the whole folder").
            Some(e) if dots(&e.name) => {}
            Some(e) if seen.insert(e.name.clone()) => {
                if out.entries.len() >= limits.max_entries {
                    cut = true;
                } else {
                    out.entries.push(e);
                }
            }
            Some(_) => out.refused = out.refused.saturating_add(1),
            None => out.refused = out.refused.saturating_add(1),
        }
    }
    out.outcome = match (&out.error, listing) {
        (Some(e), false) if ftp_denied(e) => Outcome::Denied,
        (Some(_), false) => Outcome::Error,
        (None, false) => {
            out.error = Some("no listing in the output".to_owned());
            Outcome::Error
        }
        // LIST is always an unverified best effort: a refused row leaves the
        // folder partial, never gone.
        (_, true) if cut || out.refused > 0 || out.error.is_some() => Outcome::Partial,
        (_, true) => Outcome::Complete,
    };
    if !out.outcome.listed() {
        out.entries.clear();
    }
    Ok(out)
}

impl Tool for NxcFtpLs {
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
        Err(ToolError::parse(
            "nxc",
            "an FTP listing is started from the Map",
        ))
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        let listing = parse_nxc_ftp_ls(output, self, &NxcDirLimits::default())?;
        Ok(ToolResult::Listing(Box::new(Filed {
            host: self.host.clone(),
            port: self.port,
            tree: RootKind::Ftp,
            root: "/".to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn ask(dir: &[&str]) -> NxcFtpLs {
        NxcFtpLs {
            host: "10.0.0.9".to_owned(),
            port: 21,
            dir: dir.iter().map(|s| (*s).to_owned()).collect(),
            identity: Some("anonymous".to_owned()),
        }
    }

    fn out(rows: &[&str]) -> Vec<u8> {
        let p = "FTP         10.0.0.9        21     host             ";
        let mut s = format!("{p}[*] Directory Listing\n");
        for r in rows {
            s.push_str(&format!("{p}{r}\n"));
        }
        s.into_bytes()
    }

    #[test]
    fn the_opening_line_is_read_with_and_without_its_marker() {
        let p = "FTP         10.0.0.9        21     host             ";
        let row = "-rw-r--r--   1 ftp ftp    51200 Dec 24  2025 notes.txt";
        for head in [
            "[*] Directory Listing",
            "Directory Listing",
            "[*] Directory Listing for pub",
        ] {
            let o = format!("{p}[*] Banner: (vsFTPd 3.0.5)\n{p}[+] anonymous: - Anonymous Login!\n{p}{head}\n{p}{row}\n");
            let l = parse_nxc_ftp_ls(o.as_bytes(), &ask(&[]), &NxcDirLimits::default()).unwrap();
            assert_eq!(l.outcome, Outcome::Complete, "{head}");
            assert_eq!(l.entries.len(), 1, "{head}");
        }
    }

    #[test]
    fn the_dot_rows_of_list_a_are_skipped_and_the_listing_stays_complete() {
        let o = out(&[
            "drwxr-xr-x   2 ftp ftp     4096 Dec 25 10:00 .",
            "drwxr-xr-x   2 ftp ftp     4096 Dec 25 10:00 ..",
            "12-02-26  02:30PM       <DIR>          .",
            "drwxr-xr-x   2 ftp ftp     4096 Dec 25 10:00 reports",
        ]);
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!((l.outcome, l.refused), (Outcome::Complete, 0));
        assert_eq!(l.entries.len(), 1);
    }

    #[test]
    fn unix_style_parses() {
        let o = out(&[
            "drwxr-xr-x   2 ftp ftp     4096 Dec 25 10:00 reports",
            "-rw-r--r--   1 ftp ftp    51200 Dec 24  2025 notes.txt",
            "lrwxrwxrwx   1 ftp ftp        7 Dec 24  2025 link -> /etc/passwd",
        ]);
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["reports", "notes.txt", "link"]);
        assert_eq!(l.entries[0].kind, EntryKind::Dir);
        assert_eq!(l.entries[1].size, Some(51200));
        assert!(l.entries.iter().all(|e| e.mtime.is_none()));
    }

    #[test]
    fn dos_style_parses() {
        let o = out(&[
            "12-25-26  10:00AM       <DIR>          reports",
            "12-24-25  09:14PM             51200    notes.txt",
        ]);
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["reports", "notes.txt"]);
        assert_eq!(l.entries[0].kind, EntryKind::Dir);
        assert_eq!(l.entries[1].size, Some(51200));
    }

    /// RT4: a file name with a line break forges a row for a folder. The
    /// real row is then the second of its name, so the listing is partial.
    #[test]
    fn a_forged_row_never_leaves_the_listing_complete() {
        let o = out(&[
            "-rw-r--r--   1 ftp ftp        1 Dec 24  2025 a",
            "-rw-r--r--   1 ftp ftp        1 Dec 24  2025 Payroll",
            "drwxr-xr-x   2 ftp ftp     4096 Dec 25 10:00 Payroll",
        ]);
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!((l.outcome, l.refused), (Outcome::Partial, 1));
        let mut o = out(&["-rw-r--r--   1 ftp ftp        1 Dec 24  2025 a"]);
        o.extend_from_slice(b"rest of the name\n");
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Partial);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]
        /// Random bytes spliced into a real list, so they reach the rows.
        #[test]
        fn spliced_bytes_never_panic_and_never_pass_as_complete(
            bytes in proptest::collection::vec(any::<u8>(), 1..512),
        ) {
            let mut o = out(&["-rw-r--r--   1 ftp ftp        1 Dec 24  2025 a"]);
            o.extend_from_slice(&bytes);
            let l = parse_nxc_ftp_ls(&o, &ask(&["d"]), &NxcDirLimits::default()).unwrap();
            for e in &l.entries {
                prop_assert!(valid_segment(&e.name, crate::rtree::MAX_NAME));
            }
            if l.outcome == Outcome::Complete {
                // Only blank output adds nothing.
                prop_assert_eq!(l.entries.len(), 1);
            }
        }

        #[test]
        fn never_panics_and_names_are_one_segment(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
            let l = parse_nxc_ftp_ls(&bytes, &ask(&["d"]), &NxcDirLimits::default()).unwrap();
            prop_assert_eq!(&l.dir, &["d".to_owned()]);
            for e in &l.entries {
                prop_assert!(valid_segment(&e.name, crate::rtree::MAX_NAME));
            }
        }
    }

    /// CRASHTOOLS-7: only a symlink's row has a ` -> target`; a file may
    /// have the arrow in its name, and cutting it names another file.
    #[test]
    fn an_arrow_in_a_file_name_is_part_of_the_name() {
        let o = out(&["-rw-r--r--   1 ftp ftp        5 Dec 24  2025 a -> b.txt"]);
        let l = parse_nxc_ftp_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a -> b.txt"]);
    }
}
