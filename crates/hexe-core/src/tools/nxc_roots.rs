//! The roots `nxc` lists on a service that is not SMB (Map sources 2,
//! `MAP-SRC2`): the export table of `nxc nfs <host> --shares` and the one
//! root a successful `nxc ftp <host> -u … -p …` login stands for.
//!
//! Written against NetExec's source (`nxc/protocols/nfs.py`, `ftp.py`,
//! `main` on 2026-12-21); nxc was not installed on the build machine, so
//! **no line of this was checked against a live run** (QA entry open).
//!
//! ```text
//! NFS  10.0.0.5  2049  10.0.0.5  UID        Perms    Storage Usage    Share                          Access List
//! NFS  10.0.0.5  2049  10.0.0.5  ---        -----    -------------    -----                          -----------
//! NFS  10.0.0.5  2049  10.0.0.5  1000       rw-      1.2GB/50.0GB     /export/data                   10.0.0.0/24
//! FTP  10.0.0.9  21    10.0.0.9  [+] anonymous: - Anonymous Login!
//! ```
//!
//! An export is kept when its name is an absolute path HEXE can pass back
//! ([`valid_root`]); the access list is kept as its remark. The names and
//! remarks are the server's: untrusted, cleaned of control characters.
//! Only `--shares` is read: the recursive `--enum-shares` is never offered
//! (user decision F9).

use super::nxc::{peel, split_prefix_for, strip_ansi};
use crate::rtree::{valid_root, FiledRoots, RootInfo, RootKind};

/// The identity an NFS listing is filed under (NFS has no login).
pub const NFS_IDENTITY: &str = "nfs";
/// Most output read, in bytes.
const MAX_BYTES: usize = 8 << 20;
/// Most lines read.
const MAX_LINES: usize = 100_000;
/// Most roots kept per endpoint.
const MAX_ROOTS: usize = 256;
/// Longest remark kept, in bytes.
const MAX_REMARK: usize = 256;

fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

fn slot<'a>(
    all: &'a mut Vec<FiledRoots>,
    host: &str,
    port: u16,
    tree: RootKind,
    identity: &str,
) -> Option<&'a mut FiledRoots> {
    let at = all
        .iter()
        .position(|f| f.host == host && f.port == port && f.tree == tree && f.identity == identity);
    let at = match at {
        Some(i) => i,
        None if all.len() >= 64 => return None,
        None => {
            all.push(FiledRoots {
                host: host.to_owned(),
                port,
                tree,
                identity: identity.to_owned(),
                roots: Vec::new(),
            });
            all.len() - 1
        }
    };
    all.get_mut(at)
}

/// One row of the `--shares` table: uid, perms, storage, export, access.
fn export_row(msg: &str) -> Option<RootInfo> {
    let (_uid, r) = peel(msg)?;
    let (perms, r) = peel(r)?;
    if perms.len() != 3
        || !perms
            .bytes()
            .all(|b| matches!(b, b'r' | b'w' | b'x' | b'-'))
    {
        return None;
    }
    let (_storage, r) = peel(r)?;
    let (name, access) = peel(r)?;
    if !valid_root(RootKind::NfsExport, name) {
        return None;
    }
    let access = clean(access.trim(), MAX_REMARK);
    Some(RootInfo {
        name: name.to_owned(),
        read: perms.contains('r'),
        write: perms.contains('w'),
        remark: (!access.is_empty()).then_some(access),
    })
}

/// The identity of an FTP `[+] user:pass` login line.
fn ftp_login(msg: &str) -> Option<String> {
    let rest = msg.strip_prefix("[+]")?.trim_start();
    if rest.starts_with("Downloaded:") {
        return None;
    }
    let (creds, tail) = peel(rest)?;
    let (user, _) = creds.split_once(':')?;
    if tail.contains("Anonymous Login") || user.is_empty() || user == "anonymous" {
        return Some("anonymous".to_owned());
    }
    let user = clean(user, 128).to_lowercase();
    (!user.is_empty()).then_some(user)
}

/// The NFS exports and FTP roots in one nxc run's output. Never fails:
/// output it cannot read gives nothing.
pub fn parse_nxc_roots(output: &[u8]) -> Vec<FiledRoots> {
    let mut all = Vec::new();
    if output.len() > MAX_BYTES {
        return all;
    }
    let text = String::from_utf8_lossy(output);
    // The endpoint whose export table is open.
    let mut table: Option<(String, u16)> = None;
    for raw in text.split('\n').take(MAX_LINES) {
        let line = strip_ansi(raw.trim_end_matches('\r'));
        if let Some(p) = split_prefix_for(&line, "nfs") {
            if p.msg.starts_with("UID") && p.msg.contains("Share") && p.msg.contains("Access") {
                table = Some((p.host.to_owned(), p.port));
                continue;
            }
            let open = table
                .as_ref()
                .is_some_and(|(h, port)| h == p.host && *port == p.port);
            if !open || p.msg.starts_with("---") {
                continue;
            }
            if p.msg.starts_with('[') {
                table = None;
                continue;
            }
            let Some(row) = export_row(p.msg) else {
                continue;
            };
            if let Some(f) = slot(&mut all, p.host, p.port, RootKind::NfsExport, NFS_IDENTITY) {
                if f.roots.len() < MAX_ROOTS && !f.roots.iter().any(|r| r.name == row.name) {
                    f.roots.push(row);
                }
            }
        } else if let Some(p) = split_prefix_for(&line, "ftp") {
            let Some(identity) = ftp_login(p.msg) else {
                continue;
            };
            if let Some(f) = slot(&mut all, p.host, p.port, RootKind::Ftp, &identity) {
                if f.roots.is_empty() {
                    f.roots.push(RootInfo {
                        name: "/".to_owned(),
                        read: true,
                        write: false,
                        remark: None,
                    });
                }
            }
        }
    }
    all.retain(|f| !f.roots.is_empty());
    all
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    const NFS: &str = "NFS         10.0.0.5        2049   10.0.0.5         ";
    const FTP: &str = "FTP         10.0.0.9        21     10.0.0.9         ";

    #[test]
    fn the_export_table_becomes_roots_with_access() {
        let out = format!(
            "{NFS}[*] Supported NFS versions: (3, 4) (root escape:True)\n\
             {NFS}[*] Enumerating NFS Shares\n\
             {NFS}UID        Perms    Storage Usage    Share                          Access List\n\
             {NFS}---        -----    -------------    -----                          -----------\n\
             {NFS}1000       rw-      1.2GB/50.0GB     /export/data                   10.0.0.0/24, 10.1.0.7\n\
             {NFS}0          r--      3.0GB/50.0GB     /srv/backup                    *\n\
             {NFS}0          ---      0B/0B            /export/private                No network\n\
             {NFS}0          rw-      0B/0B            --put-file                     *\n\
             {NFS}0          rw-      0B/0B            /export/../etc                 *\n"
        );
        let got = parse_nxc_roots(out.as_bytes());
        assert_eq!(got.len(), 1);
        let f = &got[0];
        assert_eq!(
            (f.host.as_str(), f.port, f.tree),
            ("10.0.0.5", 2049, RootKind::NfsExport)
        );
        assert_eq!(f.identity, "nfs");
        let names: Vec<_> = f
            .roots
            .iter()
            .map(|r| (r.name.as_str(), r.read, r.write))
            .collect();
        assert_eq!(
            names,
            [
                ("/export/data", true, true),
                ("/srv/backup", true, false),
                ("/export/private", false, false)
            ],
            "a name that is no absolute path, or climbs, is not kept"
        );
        assert_eq!(f.roots[0].remark.as_deref(), Some("10.0.0.0/24, 10.1.0.7"));
    }

    #[test]
    fn an_ftp_login_is_one_root() {
        let anon =
            format!("{FTP}[*] Banner: vsFTPd 3.0.5\n{FTP}[+] anonymous: - Anonymous Login!\n");
        let got = parse_nxc_roots(anon.as_bytes());
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].tree, got[0].identity.as_str()),
            (RootKind::Ftp, "anonymous")
        );
        assert_eq!(got[0].roots[0].name, "/");
        let user = format!("{FTP}[+] Backup:hunter2\n{FTP}[+] Downloaded: a:b\n");
        let got = parse_nxc_roots(user.as_bytes());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].identity, "backup");
        // A refused login is no root.
        let no = format!("{FTP}[-] anonymous: (Response:530 Login incorrect.)\n");
        assert!(parse_nxc_roots(no.as_bytes()).is_empty());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]
        #[test]
        fn never_panics_and_every_root_is_usable(
            lines in proptest::collection::vec(
                prop_oneof![
                    any::<Vec<u8>>().prop_map(|b| String::from_utf8_lossy(&b).into_owned()),
                    "[ -~]{0,60}",
                    "[0-9]{1,5} +[rwx-]{3} +[0-9A-Z./]{1,9} +[ -~]{0,40}",
                    "\\[\\+\\] [ -~]{0,30}",
                    Just("UID Perms Storage Usage Share Access List".to_owned()),
                ],
                0..40,
            ),
            ftp in any::<bool>(),
        ) {
            let pfx = if ftp { FTP } else { NFS };
            let out: String = lines.iter().map(|l| format!("{pfx}{l}\n")).collect();
            for f in parse_nxc_roots(out.as_bytes()) {
                prop_assert!(!f.roots.is_empty() && f.roots.len() <= MAX_ROOTS);
                prop_assert!(!f.identity.is_empty() && !f.identity.chars().any(char::is_control));
                for r in &f.roots {
                    prop_assert!(valid_root(f.tree, &r.name));
                    prop_assert!(r.remark.as_deref().is_none_or(|x| x.len() <= MAX_REMARK));
                }
            }
        }
    }
}
