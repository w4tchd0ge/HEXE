//! NetExec adapter (S7): best-effort parsing of `nxc smb`'s human-readable
//! output into [`SmbResult`]s.
//!
//! nxc prints one line per event, prefixed with four columns:
//!
//! ```text
//! SMB   192.0.2.20   445   FS01   [*] Windows Server 2016 Build 14393 x64 (name:FS01) (domain:corp.example) (signing:False) (SMBv1:True)
//! SMB   192.0.2.20   445   FS01   [+] corp.example\: (Guest)
//! SMB   192.0.2.20   445   FS01   [-] corp.example\guest: STATUS_ACCOUNT_DISABLED
//! SMB   192.0.2.20   445   FS01   [*] Enumerated shares
//! SMB   192.0.2.20   445   FS01   Share           Permissions     Remark
//! SMB   192.0.2.20   445   FS01   -----           -----------     ------
//! SMB   192.0.2.20   445   FS01   Public          READ,WRITE      Everyone
//! ```
//!
//! Newer releases print a `Type` column between the permissions and the
//! remark (`DISK`, `IPC`, `PRINTER`) and may qualify a permission
//! (`WRITE (ACL)`); both tables are read (`MAP-SRC`):
//!
//! ```text
//! SMB   192.0.2.20   445   FS01   Share           Permissions     Type       Remark
//! SMB   192.0.2.20   445   FS01   Public          READ,WRITE      DISK       Everyone
//! ```
//!
//! The text is the scanned host's to shape (OS, names, share names and
//! remarks) and the tool's (the rest), and its format is not a stable
//! interface, so the parser is strict about what it takes and lenient
//! about what it skips:
//!
//! - input over [`NxcLimits::max_bytes`] is refused; ANSI escape sequences
//!   (nxc colours its output) are removed before parsing; invalid UTF-8
//!   is replaced, never trusted;
//! - only lines whose first column is `SMB`, whose third is a port and
//!   whose second is an address or host name are read; anything else is
//!   skipped (the raw output keeps it);
//! - endpoints, logins and shares are capped (a cut sets
//!   [`SmbResult::truncated`]); every kept string is cut at
//!   [`NxcLimits::max_field`] bytes on a character boundary and has its
//!   control characters removed;
//! - the secret part of a login line (`user:<secret>`) is never kept: the
//!   job manager scrubs it from the output before parsing anyway.
//!
//! Output with no SMB line at all is an error (the job keeps its raw
//! output and says why).

use super::command::CommandSpec;
use super::discovery::Discovery;
use super::error::ToolError;
use super::target::ToolTarget;
use super::{HostOs, Tool, ToolOptions, ToolResult};
use crate::assets::{SmbLogin, SmbResult, SmbShare};

/// Caps for [`parse_nxc_smb_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxcLimits {
    /// Largest input.
    pub max_bytes: usize,
    /// Most lines read.
    pub max_lines: usize,
    /// Most endpoints.
    pub max_hosts: usize,
    /// Most logins per endpoint.
    pub max_logins: usize,
    /// Most shares per endpoint.
    pub max_shares: usize,
    /// Longest kept string, in bytes.
    pub max_field: usize,
}

impl Default for NxcLimits {
    fn default() -> Self {
        Self {
            max_bytes: 8 * 1024 * 1024,
            max_lines: 200_000,
            max_hosts: 64,
            max_logins: 64,
            max_shares: 1024,
            max_field: 512,
        }
    }
}

/// A parsed nxc report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NxcReport {
    /// One result per endpoint, in order of first appearance.
    pub results: Vec<SmbResult>,
    /// The NFS exports and FTP roots the run listed (`MAP-SRC2`).
    pub roots: Vec<crate::rtree::FiledRoots>,
}

/// The NetExec adapter (parser only: S3's action templates build the
/// command).
#[derive(Debug, Clone, Copy, Default)]
pub struct Nxc;

fn parse_err(m: impl Into<String>) -> ToolError {
    ToolError::parse("nxc", m)
}

/// `s` without control characters, cut to `max` bytes on a character
/// boundary, trimmed.
fn clean(s: &str, max: usize) -> String {
    let s: String = s.trim().chars().filter(|c| !c.is_control()).collect();
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

/// `line` with ANSI escape sequences removed: CSI (`ESC [ … final`), OSC
/// (`ESC ] … BEL` or `ESC \`), and two-byte escapes.
pub(crate) fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for n in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(n) = chars.next() {
                    if n == '\x07' {
                        break;
                    }
                    if n == '\x1b' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The four prefix columns and the message of one nxc line.
pub(crate) struct Prefixed<'a> {
    pub(crate) host: &'a str,
    pub(crate) port: u16,
    pub(crate) msg: &'a str,
}

/// Splits `SMB <host> <port> <name> <message>`; `None` for other lines.
/// Peels one whitespace-run-delimited token off the front of `s`,
/// returning the token and the rest (already trimmed on the left). `None`
/// when `s` is only whitespace. nxc pads its columns with runs of spaces,
/// so single-char splitting would read empty fields.
pub(crate) fn peel(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    Some((&s[..end], s[end..].trim_start()))
}

pub(crate) fn split_prefix(line: &str) -> Option<Prefixed<'_>> {
    split_prefix_for(line, "smb")
}

/// Like [`split_prefix`] but for a given nxc protocol prefix (`smb`,
/// `nfs`, `ftp`): `<PROTO> <host> <port> <hostname>  <msg>`.
pub(crate) fn split_prefix_for<'a>(line: &'a str, want_proto: &str) -> Option<Prefixed<'a>> {
    let mut rest = line.trim_start();
    let mut cols: [&str; 4] = [""; 4];
    for slot in &mut cols {
        let end = rest.find(char::is_whitespace)?;
        *slot = rest.get(..end)?;
        rest = rest.get(end..)?.trim_start();
    }
    let [proto, host, port, _name] = cols;
    if !proto.eq_ignore_ascii_case(want_proto) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|p| *p != 0)?;
    let h = host
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .unwrap_or(host);
    let valid =
        crate::assets::validate::ip(h).is_ok() || crate::assets::validate::hostname(h).is_ok();
    if !valid {
        return None;
    }
    Some(Prefixed {
        host,
        port,
        msg: rest.trim_end(),
    })
}

/// The banner keys the parser reads.
const BANNER_KEYS: [&str; 5] = ["name", "domain", "signing", "smbv1", "null auth"];

/// The `(key:value)` groups of a banner with a key in [`BANNER_KEYS`] (the
/// last value of each: nxc's own groups follow the host's strings) and
/// where the first `(key:value)` group starts. At most one entry per key,
/// so a line of a million groups costs no memory (QA S7).
fn banner_groups(msg: &str) -> (usize, Vec<(String, String)>) {
    let mut groups = Vec::new();
    let mut first: Option<usize> = None;
    let mut from = 0;
    while let Some(open) = msg.get(from..).and_then(|s| s.find('(')).map(|i| from + i) {
        let Some(close) = msg.get(open..).and_then(|s| s.find(')')).map(|i| open + i) else {
            break;
        };
        let inner = msg.get(open + 1..close).unwrap_or_default();
        from = close + 1;
        let Some((k, v)) = inner.split_once(':') else {
            continue;
        };
        let key_ok = !k.is_empty()
            && k.len() <= 24
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
        if !key_ok {
            continue;
        }
        first.get_or_insert(open);
        let key = k.trim().to_ascii_lowercase();
        if !BANNER_KEYS.contains(&key.as_str()) {
            continue;
        }
        let value = v.trim().to_owned();
        // An empty name or domain never replaces one (as before the cap).
        if value.is_empty() && matches!(key.as_str(), "name" | "domain") {
            continue;
        }
        match groups.iter_mut().find(|(g, _)| *g == key) {
            Some(slot) => slot.1 = value,
            None => groups.push((key, value)),
        }
    }
    (first.unwrap_or(msg.len()), groups)
}

fn truthy(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Some(true),
        "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// `DOMAIN\user:<rest>` after `[+]`/`[-]`: the login, never the secret.
fn parse_login(body: &str, ok: bool, max: usize) -> Option<SmbLogin> {
    let bs = body.find('\\')?;
    let colon = body.get(bs..)?.find(':').map(|i| bs + i)?;
    let domain = body.get(..bs)?;
    let user = body.get(bs + 1..colon)?;
    if domain.is_empty() || domain.contains(char::is_whitespace) || user.contains('\\') {
        return None;
    }
    let tail = body.get(colon + 1..).unwrap_or_default();
    let status = tail
        .split_whitespace()
        .rev()
        .find(|t| t.starts_with("STATUS_"))
        .filter(|t| {
            t.len() <= 64
                && t.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
        .map(str::to_owned);
    Some(SmbLogin {
        domain: clean(domain, max),
        user: clean(user, max),
        ok,
        guest: tail.contains("(Guest)"),
        admin: tail.contains("(Pwn3d!)"),
        status,
    })
}

/// The share table's column starts (in characters), from its header.
#[derive(Debug, Clone, Copy)]
struct Columns {
    perms: usize,
    /// The `Type` column of newer nxc releases, if the header has one.
    kind: Option<usize>,
    remark: usize,
}

/// One permission word: `READ`, `WRITE`, or one of them qualified
/// (`WRITE (ACL)`, `WRITE (SUBDIR)`).
fn perm_of(p: &str) -> Option<(bool, bool)> {
    let p = p.trim().to_ascii_uppercase();
    let (word, rest) = match p.split_once(char::is_whitespace) {
        Some((w, r)) => (w, r.trim()),
        None => (p.as_str(), ""),
    };
    let qualified = rest.is_empty()
        || (rest.len() <= 16
            && rest.starts_with('(')
            && rest.ends_with(')')
            && rest
                .get(1..rest.len() - 1)
                .is_some_and(|q| q.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')));
    match (word, qualified) {
        ("READ", true) => Some((true, false)),
        ("WRITE", true) => Some((false, true)),
        _ => None,
    }
}

fn perms_of(s: &str) -> Option<(bool, bool)> {
    let s = s.trim();
    if s.is_empty() {
        return Some((false, false));
    }
    let (mut read, mut write) = (false, false);
    for p in s.split(',') {
        let (r, w) = perm_of(p)?;
        read |= r;
        write |= w;
    }
    Some((read, write))
}

/// The share types nxc prints in its `Type` column (impacket's names).
const SHARE_TYPES: [&str; 8] = [
    "DISK", "IPC", "PRINTER", "PRINTQ", "DEVICE", "COMM", "SPECIAL", "UNKNOWN",
];

fn share_type(word: &str) -> Option<String> {
    let w = word.trim();
    SHARE_TYPES.contains(&w).then(|| w.to_owned())
}

/// One share row, by the header's columns; a name too long for its column
/// pushes the rest right, so then the permissions are found as a token.
fn parse_share(msg: &str, cols: Columns, max: usize) -> Option<SmbShare> {
    let chars: Vec<char> = msg.chars().collect();
    let take = |a: usize, b: usize| -> String {
        chars
            .get(a.min(chars.len())..b.min(chars.len()))
            .unwrap_or_default()
            .iter()
            .collect()
    };
    let perms_end = cols.kind.unwrap_or(cols.remark);
    let aligned = cols.perms > 0
        && perms_end > cols.perms
        && cols.remark >= perms_end
        && (chars.len() <= cols.perms
            || chars.get(cols.perms - 1).is_some_and(|c| c.is_whitespace()));
    if aligned {
        let name = take(0, cols.perms);
        let perms = take(cols.perms, perms_end);
        // With a Type column its cell must be a type (or empty): anything
        // else means the row is not on the header's columns.
        let kind = match cols.kind {
            Some(k) => {
                let cell = take(k, cols.remark);
                match (cell.trim().is_empty(), share_type(&cell)) {
                    (true, _) => Some(None),
                    (false, Some(t)) => Some(Some(t)),
                    (false, None) => None,
                }
            }
            None => Some(None),
        };
        if let (false, Some((read, write)), Some(kind)) =
            (name.trim().is_empty(), perms_of(&perms), kind)
        {
            let remark = clean(&take(cols.remark, chars.len()), max);
            return Some(SmbShare {
                name: clean(&name, max),
                read,
                write,
                remark: (!remark.is_empty()).then_some(remark),
                kind,
            });
        }
    }
    // Long name: `<name> <PERMS> [<TYPE>] <remark>`, the first permissions
    // token after the first word splits it.
    let words: Vec<&str> = msg.split_whitespace().collect();
    let at = words
        .iter()
        .skip(1)
        .position(|w| perms_of(w).is_some_and(|p| p != (false, false)))
        .map(|i| i + 1);
    // A leading type word of the rest, when the table has the column.
    let typed = |rest: &[&str]| -> (Option<String>, String) {
        match (cols.kind, rest.first().and_then(|w| share_type(w))) {
            (Some(_), Some(t)) => (Some(t), rest.get(1..).unwrap_or_default().join(" ")),
            _ => (None, rest.join(" ")),
        }
    };
    let (name, read, write, kind, remark) = match at {
        Some(i) => {
            let (r, w) = perms_of(words.get(i)?)?;
            // A qualifier of the permission (`WRITE (ACL)`) is not remark.
            let mut rest = words.get(i + 1..)?;
            if rest
                .first()
                .is_some_and(|q| perm_of(&format!("WRITE {q}")).is_some())
            {
                rest = rest.get(1..).unwrap_or_default();
            }
            let (kind, remark) = typed(rest);
            (words.get(..i)?.join(" "), r, w, kind, remark)
        }
        None => {
            // No permissions: name up to the first run of two spaces.
            let t = msg.trim();
            match t.find("  ") {
                Some(i) => {
                    let rest: Vec<&str> = t.get(i..)?.split_whitespace().collect();
                    let (kind, remark) = typed(&rest);
                    (t.get(..i)?.to_owned(), false, false, kind, remark)
                }
                None => (t.to_owned(), false, false, None, String::new()),
            }
        }
    };
    let name = clean(&name, max);
    if name.is_empty() {
        return None;
    }
    let remark = clean(&remark, max);
    Some(SmbShare {
        name,
        read,
        write,
        remark: (!remark.is_empty()).then_some(remark),
        kind,
    })
}

/// Per-endpoint parse state.
struct Endpoint {
    result: SmbResult,
    /// The share table's columns while one is being read.
    table: Option<Columns>,
    /// The table's separator line was seen.
    rows: bool,
}

/// Parses `nxc smb` output with [`NxcLimits::default`].
pub fn parse_nxc_smb(output: &[u8]) -> Result<NxcReport, ToolError> {
    parse_nxc_smb_with(output, &NxcLimits::default())
}

/// Parses `nxc smb` output (see the module docs).
pub fn parse_nxc_smb_with(output: &[u8], limits: &NxcLimits) -> Result<NxcReport, ToolError> {
    if output.len() > limits.max_bytes {
        return Err(parse_err(format!(
            "output is larger than {} bytes",
            limits.max_bytes
        )));
    }
    let text = String::from_utf8_lossy(output);
    let max = limits.max_field;
    let mut eps: Vec<Endpoint> = Vec::new();
    let mut lines_cut = false;
    let mut any = false;
    for (n, raw) in text.split('\n').enumerate() {
        if n >= limits.max_lines {
            lines_cut = true;
            break;
        }
        let line = strip_ansi(raw.trim_end_matches('\r'));
        let Some(p) = split_prefix(&line) else {
            continue;
        };
        any = true;
        let host = clean(p.host, max);
        let idx = match eps
            .iter()
            .position(|e| e.result.host == host && e.result.port == Some(p.port))
        {
            Some(i) => i,
            None if eps.len() >= limits.max_hosts => {
                if let Some(first) = eps.first_mut() {
                    first.result.truncated = true;
                }
                continue;
            }
            None => {
                eps.push(Endpoint {
                    result: SmbResult {
                        host,
                        port: Some(p.port),
                        ..SmbResult::default()
                    },
                    table: None,
                    rows: false,
                });
                eps.len() - 1
            }
        };
        let Some(ep) = eps.get_mut(idx) else { continue };
        let msg = p.msg;
        let marker = msg
            .get(..3)
            .filter(|m| m.starts_with('[') && m.ends_with(']'));
        if let Some(m) = marker {
            ep.table = None;
            ep.rows = false;
            let body = msg.get(3..).unwrap_or_default().trim_start();
            match m {
                "[*]" if body.contains("(name:") || body.contains("(signing:") => {
                    let (os_end, groups) = banner_groups(body);
                    let os = clean(body.get(..os_end).unwrap_or_default(), max);
                    if !os.is_empty() {
                        ep.result.os = Some(os);
                    }
                    for (k, v) in groups {
                        match k.as_str() {
                            "name" if !v.is_empty() => ep.result.name = Some(clean(&v, max)),
                            "domain" if !v.is_empty() => ep.result.domain = Some(clean(&v, max)),
                            "signing" => ep.result.signing_required = truthy(&v),
                            "smbv1" => ep.result.smbv1 = truthy(&v),
                            "null auth" => ep.result.null_auth = truthy(&v),
                            _ => {}
                        }
                    }
                }
                "[*]" if body.to_ascii_lowercase().starts_with("enumerated shares") => {
                    if ep.result.shares.is_none() {
                        ep.result.shares = Some(Vec::new());
                    }
                    ep.result.shares_as = ep.result.logins.iter().rev().find(|l| l.ok).cloned();
                }
                "[+]" | "[-]" => {
                    if let Some(l) = parse_login(body, m == "[+]", max) {
                        if ep.result.logins.len() >= limits.max_logins {
                            ep.result.truncated = true;
                        } else {
                            ep.result.logins.push(l);
                        }
                    } else if m == "[-]" && body.to_ascii_lowercase().contains("enumerating shares")
                    {
                        let why = body
                            .split_whitespace()
                            .rev()
                            .find(|t| t.starts_with("STATUS_"))
                            .unwrap_or(body);
                        ep.result.shares_error = Some(clean(why, max));
                    }
                }
                _ => {}
            }
            continue;
        }
        // The share table: header, separator, rows.
        let trimmed = msg.trim_start();
        if trimmed.starts_with("Share") && trimmed.contains("Permissions") {
            let chars: Vec<char> = msg.chars().collect();
            let find = |w: &str| -> Option<usize> {
                let w: Vec<char> = w.chars().collect();
                chars.windows(w.len()).position(|win| win == w.as_slice())
            };
            if let (Some(perms), Some(remark)) = (find("Permissions"), find("Remark")) {
                // `Type` only counts between the two (a remark may say it).
                let kind = find("Type").filter(|k| *k > perms && *k < remark);
                ep.table = Some(Columns {
                    perms,
                    kind,
                    remark,
                });
                ep.rows = false;
                if ep.result.shares.is_none() {
                    ep.result.shares = Some(Vec::new());
                    ep.result.shares_as = ep.result.logins.iter().rev().find(|l| l.ok).cloned();
                }
            }
            continue;
        }
        let Some(cols) = ep.table else { continue };
        if !ep.rows {
            ep.rows = trimmed.starts_with("---");
            continue;
        }
        if let Some(share) = parse_share(msg, cols, max) {
            let list = ep.result.shares.get_or_insert_with(Vec::new);
            if list.len() >= limits.max_shares {
                ep.result.truncated = true;
            } else if !list.iter().any(|s| s.name == share.name) {
                list.push(share);
            }
        }
    }
    if !any {
        return Err(parse_err("no SMB lines in the output"));
    }
    let mut results: Vec<SmbResult> = eps.into_iter().map(|e| e.result).collect();
    if lines_cut {
        for r in &mut results {
            r.truncated = true;
        }
    }
    Ok(NxcReport {
        results,
        roots: Vec::new(),
    })
}

impl Tool for Nxc {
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
        match os {
            HostOs::Windows => "pipx install git+https://github.com/Pennyw0rth/NetExec",
            _ => "pipx install git+https://github.com/Pennyw0rth/NetExec  (Kali: sudo apt install netexec)",
        }
        .to_owned()
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        let mut spec = CommandSpec::new(super::program_for(self, opts))
            .arg("smb")
            .arg(target.value());
        spec.env.clone_from(&opts.env);
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        // An `nxc nfs` or `nxc ftp` run has no SMB line: its roots are
        // the report.
        let roots = super::nxc_roots::parse_nxc_roots(output);
        match parse_nxc_smb(output) {
            Ok(mut report) => {
                report.roots = roots;
                Ok(ToolResult::Nxc(report))
            }
            Err(e) if roots.is_empty() => Err(e),
            Err(_) => Ok(ToolResult::Nxc(NxcReport {
                results: Vec::new(),
                roots,
            })),
        }
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Nxc(report) = result else {
            return Vec::new();
        };
        report
            .results
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| Discovery::Smb(Box::new(r.clone())))
            .chain(
                report
                    .roots
                    .iter()
                    .map(|f| Discovery::RemoteRoots(Box::new(f.clone()))),
            )
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const PFX: &str = "SMB         192.0.2.20      445    FS01             ";

    fn out(lines: &[&str]) -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{PFX}{l}\n"))
            .collect::<String>()
            .into_bytes()
    }

    fn one(lines: &[&str]) -> SmbResult {
        let r = parse_nxc_smb(&out(lines)).unwrap();
        assert_eq!(r.results.len(), 1);
        r.results.into_iter().next().unwrap()
    }

    #[test]
    fn banner_gives_host_info_signing_and_smbv1() {
        let r = one(&["[*] Windows Server 2016 Standard 14393 x64 (name:FS01) (domain:corp.example) (signing:False) (SMBv1:True) (Null Auth:True)"]);
        assert_eq!(r.host, "192.0.2.20");
        assert_eq!(r.port, Some(445));
        assert_eq!(
            r.os.as_deref(),
            Some("Windows Server 2016 Standard 14393 x64")
        );
        assert_eq!(r.name.as_deref(), Some("FS01"));
        assert_eq!(r.domain.as_deref(), Some("corp.example"));
        assert_eq!(r.signing_required, Some(false));
        assert_eq!(r.smbv1, Some(true));
        assert_eq!(r.null_auth, Some(true));
        // An OS name with parentheses but no `key:` is kept whole.
        let r = one(&["[*] Unix (Samba 4.15) (name:NAS) (domain:WG) (signing:True) (SMBv1:None)"]);
        assert_eq!(r.os.as_deref(), Some("Unix (Samba 4.15)"));
        assert_eq!(r.signing_required, Some(true));
        assert_eq!(r.smbv1, None);
    }

    #[test]
    fn logins_null_guest_and_credentialed() {
        let r = one(&[
            "[+] corp.example\\: ",
            "[-] corp.example\\guest: STATUS_ACCOUNT_DISABLED",
            "[+] corp.example\\alice:«cred:alice» (Pwn3d!)",
            "[+] corp.example\\nobody: (Guest)",
            "[-] Error enumerating shares: STATUS_ACCESS_DENIED",
        ]);
        assert_eq!(r.logins.len(), 4);
        assert!(r.logins[0].ok && r.logins[0].is_null());
        assert_eq!(
            r.logins[1].status.as_deref(),
            Some("STATUS_ACCOUNT_DISABLED")
        );
        assert!(!r.logins[1].ok);
        assert!(r.logins[2].admin);
        assert_eq!(r.logins[2].who(), "corp.example\\alice");
        assert!(r.logins[3].guest);
        assert_eq!(r.null_session(), Some(true));
        assert_eq!(r.guest_session(), Some(true));
        assert_eq!(r.shares_error.as_deref(), Some("STATUS_ACCESS_DENIED"));
    }

    #[test]
    fn share_table_with_long_names_and_spaces() {
        let r = one(&[
            "[+] corp.example\\: ",
            "[*] Enumerated shares",
            "Share           Permissions     Remark",
            "-----           -----------     ------",
            "ADMIN$                          Remote Admin",
            "IPC$            READ            Remote IPC",
            "Users Share     READ,WRITE      ",
            "AVeryLongShareNameIndeed READ,WRITE Team data",
            "LongNoPerms-0123456789  remark text",
            "[*] done",
            "Ignored         READ            after the table",
        ]);
        let shares = r.shares.as_ref().unwrap();
        let got: Vec<(&str, bool, bool, Option<&str>)> = shares
            .iter()
            .map(|s| (s.name.as_str(), s.read, s.write, s.remark.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("ADMIN$", false, false, Some("Remote Admin")),
                ("IPC$", true, false, Some("Remote IPC")),
                ("Users Share", true, true, None),
                ("AVeryLongShareNameIndeed", true, true, Some("Team data")),
                ("LongNoPerms-0123456789", false, false, Some("remark text")),
            ]
        );
        assert!(r.shares_as.as_ref().unwrap().is_null());
    }

    #[test]
    fn escapes_controls_and_foreign_lines() {
        let mut bytes = b"noise before\n\x1b[1;34mSMB\x1b[0m 192.0.2.20 445 FS01 [*] Win\x1b]52;c;AAAA\x07dows\x07\x01 (name:F\x1bS) (domain:d) (signing:True) (SMBv1:False)\n".to_vec();
        bytes.extend_from_slice(b"HTTP 192.0.2.20 80 X [*] other (name:Y)\n");
        bytes.extend_from_slice(b"SMB -oX 445 X [*] (name:Z)\n");
        bytes.extend_from_slice(b"SMB 192.0.2.20 99999 X [*] (name:Z)\n");
        bytes.extend_from_slice(b"SMB 192.0.2.20 445 X [*] \xff\xfe (name:Q)\n");
        let r = parse_nxc_smb(&bytes).unwrap();
        assert_eq!(r.results.len(), 1);
        let x = &r.results[0];
        assert_eq!(x.os.as_deref(), Some("\u{fffd}\u{fffd}"));
        assert_eq!(x.name.as_deref(), Some("Q"));
        assert!(x
            .os
            .iter()
            .chain(x.name.iter())
            .all(|s| !s.contains('\x1b')));
        assert_eq!(x.signing_required, Some(true));
    }

    #[test]
    fn caps_hold_and_nothing_is_an_error() {
        assert!(parse_nxc_smb(b"").is_err());
        assert!(parse_nxc_smb(b"just text\n").is_err());
        let limits = NxcLimits {
            max_bytes: 100,
            ..NxcLimits::default()
        };
        assert!(parse_nxc_smb_with(&[b'a'; 101], &limits).is_err());
        let limits = NxcLimits {
            max_shares: 2,
            max_field: 5,
            max_hosts: 1,
            ..NxcLimits::default()
        };
        let mut o = out(&[
            "[*] Enumerated shares",
            "Share           Permissions     Remark",
            "-----           -----------     ------",
            "AAAAAAAAAA      READ            x",
            "B               READ            x",
            "C               READ            x",
        ]);
        o.extend_from_slice(b"SMB 192.0.2.21 445 X [*] W (name:Z) (signing:True)\n");
        let r = parse_nxc_smb_with(&o, &limits).unwrap();
        assert_eq!(r.results.len(), 1);
        let x = &r.results[0];
        assert!(x.truncated);
        let shares = x.shares.as_ref().unwrap();
        assert_eq!(shares.len(), 2);
        assert_eq!(shares[0].name, "AAAAA");
    }

    /// QA-183: filler lines up to the line cap, the banner past it. The
    /// endpoint the filler named is kept as a cut result (not dropped as
    /// empty), so the detail can say the parser stopped early.
    #[test]
    fn qa183_a_result_cut_before_its_banner_is_kept() {
        let limits = NxcLimits {
            max_lines: 3,
            ..NxcLimits::default()
        };
        let o = out(&[
            "[*] filler",
            "[*] filler",
            "[*] filler",
            "[*] Windows (name:FS01) (domain:d) (signing:False) (SMBv1:True)",
        ]);
        let r = parse_nxc_smb_with(&o, &limits).unwrap();
        let [x] = r.results.as_slice() else {
            panic!("{:?}", r.results);
        };
        assert!(x.truncated);
        assert_eq!(x.signing_required, None, "the banner was past the cap");
        assert!(!x.is_empty());
        assert_eq!(Nxc.into_discoveries(&ToolResult::Nxc(r)).len(), 1);
    }

    /// QA S7: a banner of 400 000 `(key:value)` groups keeps one entry
    /// per known key (no allocation per group), and nxc's own groups,
    /// printed after the host's strings, still win over look-alikes the
    /// host put into its OS string or name.
    #[test]
    fn banner_groups_are_bounded_and_the_last_wins() {
        let mut msg = String::from("Windows ");
        for _ in 0..200_000 {
            msg.push_str("(a:b)(signing:True)");
        }
        msg.push_str(" (name:X) (domain:d) (signing:False) (SMBv1:True)");
        let (os_end, groups) = banner_groups(&msg);
        assert_eq!(os_end, "Windows ".len());
        assert_eq!(groups.len(), 4, "{:?}", groups.get(..5));
        let line = format!("[*] {msg}");
        let r = one(&[line.as_str()]);
        assert_eq!(r.signing_required, Some(false));
        assert_eq!(r.smbv1, Some(true));
        assert_eq!(r.name.as_deref(), Some("X"));
        // A spoofed group in the OS string loses to nxc's own.
        let r = one(&["[*] Evil (signing:True) (SMBv1:False) (name:N) (domain:D) (signing:False) (SMBv1:True)"]);
        assert_eq!(r.signing_required, Some(false));
        assert_eq!(r.smbv1, Some(true));
        // An empty name never replaces one.
        let r = one(&["[*] W (name:N) (name:) (signing:True)"]);
        assert_eq!(r.name.as_deref(), Some("N"));
    }

    fn no_controls(r: &SmbResult) -> bool {
        let mut strs: Vec<&str> = vec![&r.host];
        strs.extend(r.name.as_deref());
        strs.extend(r.domain.as_deref());
        strs.extend(r.os.as_deref());
        strs.extend(r.shares_error.as_deref());
        for l in &r.logins {
            strs.push(&l.domain);
            strs.push(&l.user);
            strs.extend(l.status.as_deref());
        }
        for s in r.shares.iter().flatten() {
            strs.push(&s.name);
            strs.extend(s.remark.as_deref());
        }
        strs.iter().all(|s| !s.chars().any(char::is_control))
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Arbitrary bytes after a valid prefix (and alone) never panic,
        /// and nothing kept holds a control character or exceeds the caps.
        #[test]
        fn arbitrary_output_never_panics_or_leaks_controls(
            lines in proptest::collection::vec(
                proptest::collection::vec(proptest::num::u8::ANY, 0..120), 0..24),
            prefixed in proptest::bool::ANY,
        ) {
            let limits = NxcLimits { max_field: 16, max_shares: 4, max_logins: 3, ..NxcLimits::default() };
            let mut bytes = Vec::new();
            for l in &lines {
                if prefixed {
                    bytes.extend_from_slice(PFX.as_bytes());
                }
                bytes.extend_from_slice(l);
                bytes.push(b'\n');
            }
            if let Ok(r) = parse_nxc_smb_with(&bytes, &limits) {
                for x in &r.results {
                    proptest::prop_assert!(no_controls(x));
                    proptest::prop_assert!(x.shares.as_ref().map_or(0, Vec::len) <= 4);
                    proptest::prop_assert!(x.logins.len() <= 3);
                    for s in x.shares.iter().flatten() {
                        proptest::prop_assert!(s.name.len() <= 16);
                    }
                }
            }
        }

        /// Structured lines (markers, tables, logins with odd characters).
        #[test]
        fn structured_output_never_panics(
            parts in proptest::collection::vec(
                proptest::prop_oneof![
                    proptest::strategy::Just("[*] ".to_owned()),
                    proptest::strategy::Just("[+] ".to_owned()),
                    proptest::strategy::Just("[-] ".to_owned()),
                    proptest::strategy::Just("Share  Permissions  Remark".to_owned()),
                    proptest::strategy::Just("-----  -----------  ------".to_owned()),
                    proptest::strategy::Just("(name:".to_owned()),
                    proptest::strategy::Just("(signing:".to_owned()),
                    proptest::strategy::Just(")".to_owned()),
                    proptest::strategy::Just("\\".to_owned()),
                    proptest::strategy::Just(":".to_owned()),
                    proptest::strategy::Just("READ,WRITE".to_owned()),
                    proptest::strategy::Just("\n".to_owned()),
                    proptest::strategy::Just("\x1b[".to_owned()),
                    proptest::strategy::Just("\x1b]".to_owned()),
                    "[ -~\u{80}-\u{10ffff}]{0,12}",
                ],
                0..40,
            ),
        ) {
            let text: String = parts.concat();
            let mut bytes = Vec::new();
            for l in text.split('\n') {
                bytes.extend_from_slice(PFX.as_bytes());
                bytes.extend_from_slice(l.as_bytes());
                bytes.push(b'\n');
            }
            let r = parse_nxc_smb(&bytes).unwrap();
            for x in &r.results {
                proptest::prop_assert!(no_controls(x));
            }
        }
    }

    #[test]
    fn discoveries_skip_empty_results() {
        let report = parse_nxc_smb(&out(&["[*] Connecting"])).unwrap();
        let d = Nxc.into_discoveries(&ToolResult::Nxc(report));
        assert!(d.is_empty());
        let report = parse_nxc_smb(&out(&["[*] W (name:A) (signing:True)"])).unwrap();
        let d = Nxc.into_discoveries(&ToolResult::Nxc(report));
        assert!(matches!(d.as_slice(), [Discovery::Smb(_)]));
    }
}
