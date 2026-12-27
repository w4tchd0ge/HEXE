//! `nxc nfs <host> --share=<export> --ls <path>` output as a
//! [`Listing`](crate::rtree::Listing) (Map sources 2, `MAP-SRC2`).
//!
//! Written against NetExec's source (`nxc/protocols/nfs.py`, `main` on
//! 2026-12-21); nxc was not installed on the build machine, so **no line
//! of this was checked against a live run** (`docs/arch/remote-tree.md`;
//! QA entry open). `ls()` prints, per entry:
//!
//! ```text
//! NFS  10.20.0.15  2049  host  UID        Perms  File Size     File Path
//! NFS  10.20.0.15  2049  host  ---        -----  ---------     ---------
//! NFS  10.20.0.15  2049  host  1000       drwx   1.5KB         /export/data/reports
//! NFS  10.20.0.15  2049  host  1000       -rw-   48.2MB        /export/data/db.bak
//! ```
//!
//! The row is `{uid}{perms}{file_size}{path}`; perms are four characters
//! (`d` or `-`, then `rwx`), the size is NetExec's `convert_size`
//! (`"1.5KB"`, `"0B"`, powers of 1024, or `-`), and **no modification
//! time is printed**. The path is the full resolved path; HEXE keeps only
//! its last `/`-segment, so a forged row can at most add a sibling in the
//! directory HEXE asked for (the same guarantee as SMB). A name with a
//! separator cannot appear, because the separator ends the segment.
//!
//! HEXE always passes `--share`, so NetExec's automatic filesystem-root
//! escape (used only when no share is given) is never taken, and it never
//! passes `--enum-shares` (recursive, user decision F9).

use super::discovery::Discovery;
use super::error::ToolError;
use super::nxc::{split_prefix_for, strip_ansi};
use super::nxc_dir::NxcDirLimits;
use super::target::ToolTarget;
use super::{CommandSpec, HostOs, Tool, ToolOptions, ToolResult};
use crate::rtree::{valid_segment, Entry, EntryKind, Filed, Listing, Outcome, RootKind};

/// The tool name stored with an NFS listing.
pub const NXC_NFS_LS_TOOL: &str = "nxc nfs --ls";

/// What HEXE asked nxc for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxcNfsLs {
    /// The address nxc was given.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The export (the root's name).
    pub export: String,
    /// The directory, as segments from the export (empty: the export's
    /// top).
    pub dir: Vec<String>,
    /// The uid HEXE browsed as, for the record (`nfs`).
    pub identity: Option<String>,
}

/// NetExec's `convert_size` as bytes: `"1.5KB"`, `"0B"`, `-`. Powers of
/// 1024; one decimal. `-` and anything unparseable read as no size.
pub(crate) fn convert_size(tok: &str) -> Option<u64> {
    let tok = tok.trim();
    if tok == "-" || tok.is_empty() {
        return None;
    }
    let digits_end = tok
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(tok.len());
    let (num, unit) = tok.split_at(digits_end);
    let value: f64 = num.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let scale = match unit.trim() {
        "B" | "" => 1.0,
        "KB" => 1024.0,
        "MB" => 1024f64.powi(2),
        "GB" => 1024f64.powi(3),
        "TB" => 1024f64.powi(4),
        "PB" => 1024f64.powi(5),
        _ => return None,
    };
    let bytes = value * scale;
    if bytes.is_finite() && bytes >= 0.0 {
        Some(bytes.round() as u64)
    } else {
        None
    }
}

/// The folder itself or its parent.
fn dots(name: &str) -> bool {
    name == "." || name == ".."
}

/// One table row of the `--ls` output, held against what HEXE asked.
fn row(msg: &str, max_name: usize) -> Option<Entry> {
    // uid, perms, size, path(rest). nxc pads columns with space runs, so
    // peel whitespace-delimited tokens; the path may hold spaces and slashes.
    let (_uid, r) = super::nxc::peel(msg)?;
    let (perms, r) = super::nxc::peel(r)?;
    let kind = match perms.as_bytes().first()? {
        b'd' => EntryKind::Dir,
        b'-' => EntryKind::File,
        _ => return None,
    };
    if perms.len() > 4
        || !perms
            .bytes()
            .all(|b| matches!(b, b'd' | b'r' | b'w' | b'x' | b'-'))
    {
        return None;
    }
    let (size_tok, path) = super::nxc::peel(r)?;
    let name = path.rsplit('/').next().unwrap_or(path).trim();
    if !dots(name) && !valid_segment(name, max_name) {
        return None;
    }
    Some(Entry {
        name: name.to_owned(),
        kind,
        size: convert_size(size_tok),
        mtime: None,
    })
}

/// NFS status strings that mean "you may not", as opposed to "it broke"
/// (NetExec prints `NFSSTAT3[...]` names).
fn nfs_denied(msg: &str) -> bool {
    let m = msg.to_ascii_uppercase();
    [
        "ACCES",
        "ACCESS_DENIED",
        "PERM",
        "NOTDIR",
        "STALE",
        "DENIED",
    ]
    .iter()
    .any(|s| m.contains(s))
}

/// Parses one `nxc nfs --ls` run. An error only for output over the byte
/// cap; every other failure is a listing with [`Outcome::Denied`] or
/// [`Outcome::Error`].
pub fn parse_nxc_nfs_ls(
    output: &[u8],
    ask: &NxcNfsLs,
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
        tool: NXC_NFS_LS_TOOL.to_owned(),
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
        // By host only: the prefix carries the port nxc ended on (it is
        // pointed at the portmapper), not the service row's.
        let ours = split_prefix_for(&line, "nfs").filter(|p| p.host == ask.host);
        let Some(p) = ours else {
            // RT4: inside the table every line has nxc's prefix; any other
            // is the rest of a name with a line break.
            cut |= table && !line.trim().is_empty();
            continue;
        };
        let msg = p.msg;
        if let Some(rest) = msg.strip_prefix("[-]") {
            out.error = Some(rest.trim().to_owned());
            continue;
        }
        // The header is `UID … File Path`; the separator is dashes.
        if msg.starts_with("UID") && msg.contains("File Path") {
            table = true;
            continue;
        }
        if !table || msg.starts_with("---") || msg.starts_with('[') {
            continue;
        }
        match row(msg, limits.max_name) {
            // A row that cannot be read (a name that is no segment) makes
            // the listing partial, so nothing is marked gone on its word.
            None => out.refused = out.refused.saturating_add(1),
            // The folder itself and its parent are not entries.
            Some(e) if dots(&e.name) => {}
            Some(e) if seen.insert(e.name.clone()) => {
                if out.entries.len() >= limits.max_entries {
                    cut = true;
                } else {
                    out.entries.push(e);
                }
            }
            Some(_) => out.refused = out.refused.saturating_add(1),
        }
    }
    out.outcome = match (&out.error, table) {
        (Some(e), false) if nfs_denied(e) => Outcome::Denied,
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

impl Tool for NxcNfsLs {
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
            "an NFS listing is started from the Map",
        ))
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        let listing = parse_nxc_nfs_ls(output, self, &NxcDirLimits::default())?;
        Ok(ToolResult::Listing(Box::new(Filed {
            host: self.host.clone(),
            port: self.port,
            tree: RootKind::NfsExport,
            root: self.export.clone(),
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

    fn ask(dir: &[&str]) -> NxcNfsLs {
        NxcNfsLs {
            host: "10.0.0.5".to_owned(),
            port: 2049,
            export: "/export/data".to_owned(),
            dir: dir.iter().map(|s| (*s).to_owned()).collect(),
            identity: Some("nfs".to_owned()),
        }
    }

    fn out(rows: &[&str]) -> Vec<u8> {
        let p = "NFS         10.0.0.5        2049   host             ";
        let mut s = format!("{p}UID        Perms  File Size     File Path\n");
        s.push_str(&format!("{p}---        -----  ---------     ---------\n"));
        for r in rows {
            s.push_str(&format!("{p}{r}\n"));
        }
        s.into_bytes()
    }

    #[test]
    fn convert_size_reads_binary_units() {
        assert_eq!(convert_size("0B"), Some(0));
        assert_eq!(convert_size("1.5KB"), Some(1536));
        assert_eq!(convert_size("-"), None);
        assert_eq!(convert_size("48.0MB"), Some(48 * 1024 * 1024));
        assert_eq!(convert_size("nonsense"), None);
    }

    #[test]
    fn a_folder_and_a_file_parse() {
        let o = out(&[
            "1000       drwx   1.5KB         /export/data/reports",
            "1000       -rw-   48.0MB        /export/data/db.bak",
            "0          -rw-   -             /export/data/empty",
        ]);
        let l = parse_nxc_nfs_ls(&o, &ask(&[]), &NxcDirLimits::default()).unwrap();
        assert_eq!(l.outcome, Outcome::Complete);
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["reports", "db.bak", "empty"]);
        assert_eq!(l.entries[0].kind, EntryKind::Dir);
        assert_eq!(l.entries[1].size, Some(48 * 1024 * 1024));
        assert!(l.entries.iter().all(|e| e.mtime.is_none()));
    }

    #[test]
    fn a_name_with_a_separator_cannot_be_forged_into_another_dir() {
        // The basename is kept; a crafted path at most adds a sibling here.
        let o = out(&["1000       -rw-   1B            /etc/shadow"]);
        let l = parse_nxc_nfs_ls(&o, &ask(&["reports"]), &NxcDirLimits::default()).unwrap();
        assert_eq!(
            l.entries
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["shadow"]
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]
        #[test]
        fn never_panics_and_names_are_one_segment(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
            let l = parse_nxc_nfs_ls(&bytes, &ask(&["d"]), &NxcDirLimits::default()).unwrap();
            prop_assert_eq!(&l.dir, &["d".to_owned()]);
            for e in &l.entries {
                prop_assert!(valid_segment(&e.name, crate::rtree::MAX_NAME));
            }
        }
    }
}
