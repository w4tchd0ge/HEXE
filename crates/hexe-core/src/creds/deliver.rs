//! Handing a secret to a tool: 0600 files in the job's private directory
//! (tracked so a panic or quit can wipe them), and the output scrub list
//! (the secret plus its common encodings).

use std::collections::BTreeSet;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use base64::Engine as _;
use zeroize::Zeroizing;

use super::secret::Secret;
use crate::jobs::{Redaction, MIN_SCRUB};

/// The literal an argument holds where the job manager puts the path of
/// the credential's 0600 file (`{creds.file}`).
pub const FILE_MARKER: &str = "{creds.file}";
/// The literal an argument holds where the job manager puts the secret
/// itself (`{creds.password}`, only for actions with `secret_in_argv`).
pub const SECRET_MARKER: &str = "{creds.password}";
/// Name prefix of secret files in a job directory.
pub const FILE_PREFIX: &str = "cred-";

/// Secret files written and not removed yet (wiped by
/// [`wipe_live_files`] from the panic hook and at quit).
static LIVE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Writes `secret` (no trailing newline) to a new file `name` in `dir`:
/// created 0600 in the `open` itself, never through an existing path.
/// The path is tracked until [`remove_file`].
pub fn write_file(dir: &Path, name: &str, secret: &Secret) -> io::Result<PathBuf> {
    write_bytes_file(dir, name, secret.expose().as_bytes())
}

/// [`write_file`] for secret bytes (L11: a session request file, whose
/// header values need not be UTF-8).
pub fn write_bytes_file(dir: &Path, name: &str, secret: &[u8]) -> io::Result<PathBuf> {
    let path = dir.join(name);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `create_new` (O_EXCL) never follows a link planted at the path.
        o.mode(0o600);
    }
    let mut f = o.open(&path)?;
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.clone());
    if let Err(e) = f.write_all(secret).and_then(|()| f.flush()) {
        drop(f);
        remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Overwrites the file with zeros (best effort) and unlinks it.
pub fn remove_file(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        // Only a plain file with one link is overwritten: a link a tool
        // swapped in (to a file elsewhere) is just unlinked.
        #[cfg(unix)]
        let single = std::os::unix::fs::MetadataExt::nlink(&meta) == 1;
        #[cfg(not(unix))]
        let single = true;
        if meta.is_file() && single {
            let mut o = std::fs::OpenOptions::new();
            o.write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // A link swapped in after the check is not followed.
                o.custom_flags(i32::try_from(rustix::fs::OFlags::NOFOLLOW.bits()).unwrap_or(0));
            }
            if let Ok(mut f) = o.open(path) {
                let zeros = vec![0u8; usize::try_from(meta.len()).unwrap_or(0).min(1 << 20)];
                let _ = f.write_all(&zeros);
                let _ = f.sync_all();
            }
        }
        let _ = std::fs::remove_file(path);
    }
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(path);
}

/// Removes every secret file still on disk (panic hook, quit). Never
/// blocks on a poisoned lock; returns how many it removed.
pub fn wipe_live_files() -> usize {
    let paths: Vec<PathBuf> = LIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .cloned()
        .collect();
    for p in &paths {
        remove_file(p);
    }
    paths.len()
}

/// How many secret files are on disk now (tests, diagnostics).
pub fn live_files() -> usize {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner).len()
}

/// Whether `path` is still a tracked live secret file (tests, diagnostics).
/// Unlike [`live_files`], this is scoped to one path, so a concurrent test
/// holding its own secret file cannot perturb the answer.
pub fn is_live_file(path: &Path) -> bool {
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(path)
}

/// The output scrub list for one credential: the secret, and for secrets
/// of at least [`MIN_SCRUB`] bytes its base64 (standard, padded and not,
/// URL-safe), hex (lower, upper), percent-encoded (upper and lower hex,
/// `+` for a space; and every byte `%XX`, either case), JSON-string and XML-escaped forms (how JSON and XML
/// tool output carries a secret holding `"`, `\`, `<`, `&`…, which the
/// parsers then decode), each half of an `LM:NT` hash and a hex hash in
/// either letter case, each line of a multi-line secret, plus the
/// base64 of `user:secret` and `DOMAIN\user:secret` (HTTP Basic). Each is
/// replaced by `«cred:<label>»`; longest first. Every intermediate copy
/// is wiped ([`Redaction`] wipes its own on drop).
pub fn scrub_list(secret: &Secret, label: &str, username: &str, domain: &str) -> Vec<Redaction> {
    let s = secret.expose();
    if s.is_empty() {
        return Vec::new();
    }
    let mut forms: Vec<Zeroizing<String>> = vec![Zeroizing::new(s.to_owned())];
    if s.len() >= MIN_SCRUB {
        let b = s.as_bytes();
        let std = base64::engine::general_purpose::STANDARD;
        let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let padded = Zeroizing::new(std.encode(b));
        forms.push(Zeroizing::new(padded.trim_end_matches('=').to_owned()));
        forms.push(padded);
        forms.push(Zeroizing::new(url.encode(b)));
        forms.push(Zeroizing::new(hex(b, false)));
        forms.push(Zeroizing::new(hex(b, true)));
        forms.push(Zeroizing::new(percent(s, true, false)));
        forms.push(Zeroizing::new(percent(s, false, false)));
        forms.push(Zeroizing::new(percent(s, true, true)));
        // QA-180: every byte escaped (`%43%61…`), either case.
        forms.push(Zeroizing::new(percent_all(b, true)));
        forms.push(Zeroizing::new(percent_all(b, false)));
        forms.push(Zeroizing::new(json_escaped(s)));
        forms.push(Zeroizing::new(xml_escaped(s, false)));
        forms.push(Zeroizing::new(xml_escaped(s, true)));
        if !username.is_empty() {
            let pair = Zeroizing::new(format!("{username}:{s}"));
            forms.push(Zeroizing::new(std.encode(pair.as_bytes())));
            if !domain.is_empty() {
                let pair = Zeroizing::new(format!("{domain}\\{username}:{s}"));
                forms.push(Zeroizing::new(std.encode(pair.as_bytes())));
            }
        }
    }
    // QA S7: an NTLM hash given as `LM:NT` is printed by nxc (and other
    // tools) as its NT half only (`DOMAIN\user:<NT>`), so each half goes
    // too; a hex hash also in the other letter case (tools differ).
    for part in hash_parts(s) {
        forms.push(Zeroizing::new(part.to_ascii_lowercase()));
        forms.push(Zeroizing::new(part.to_ascii_uppercase()));
    }
    // Output is scrubbed line by line, so a secret with a line break never
    // matches whole there: each of its lines goes too.
    if s.contains(['\n', '\r']) {
        for part in s.split(['\n', '\r']) {
            if part.len() >= MIN_SCRUB {
                forms.push(Zeroizing::new(part.to_owned()));
            }
        }
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let mut out: Vec<Redaction> = Vec::new();
    for f in forms {
        if !f.is_empty() && !out.iter().any(|r| r.secret == *f.as_str()) {
            out.push(Redaction {
                secret: f.as_str().to_owned(),
                label: label.to_owned(),
            });
        }
    }
    out
}

/// The hex hashes inside `s` when it is shaped like an NTLM hash: the
/// whole of a 32-hex-digit `NT`, or `s`, `LM` and `NT` of `LM:NT`.
/// Empty otherwise.
fn hash_parts(s: &str) -> Vec<&str> {
    let hex32 = |p: &str| p.len() == 32 && p.bytes().all(|b| b.is_ascii_hexdigit());
    match s.split_once(':') {
        Some((lm, nt)) if hex32(lm) && hex32(nt) => vec![s, lm, nt],
        None if hex32(s) => vec![s],
        _ => Vec::new(),
    }
}

/// Hex of `b`.
fn hex(b: &[u8], upper: bool) -> String {
    const LOWER: &[u8; 16] = b"0123456789abcdef";
    const UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let digits = if upper { UPPER } else { LOWER };
    let mut out = String::with_capacity(b.len() * 2);
    for x in b {
        for d in [x >> 4, x & 0xf] {
            out.extend(digits.get(usize::from(d)).map(|c| char::from(*c)));
        }
    }
    out
}

/// Every byte of `b` as `%XX`.
fn percent_all(b: &[u8], upper: bool) -> String {
    let mut out = String::with_capacity(b.len() * 3);
    for x in b {
        out.push('%');
        out.push_str(&hex(&[*x], upper));
    }
    out
}

/// `application/x-www-form-urlencoded`-style escaping of everything but
/// unreserved characters (`upper`: hex digits; `plus`: a space is `+`).
fn percent(s: &str, upper: bool, plus: bool) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else if plus && b == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push_str(&hex(&[b], upper));
        }
    }
    out
}

/// `s` as it appears inside a JSON string (without the quotes).
fn json_escaped(s: &str) -> String {
    let quoted = Zeroizing::new(serde_json::to_string(s).unwrap_or_default());
    quoted
        .strip_prefix('"')
        .and_then(|q| q.strip_suffix('"'))
        .unwrap_or_default()
        .to_owned()
}

/// `s` with XML's predefined entities (`quotes`: `"` and `'` too).
fn xml_escaped(s: &str, quotes: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quotes => out.push_str("&quot;"),
            '\'' if quotes => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::jobs::redact_str;

    #[test]
    fn scrub_covers_common_encodings() {
        let s = Secret::new("p@ss w0rd!");
        let list = scrub_list(&s, "lab", "admin", "CORP");
        let b64 = base64::engine::general_purpose::STANDARD;
        for (text, leaked) in [
            ("pw=p@ss w0rd!".to_owned(), "p@ss w0rd!".to_owned()),
            (
                format!("x {} y", b64.encode("p@ss w0rd!")),
                b64.encode("p@ss w0rd!"),
            ),
            (
                "hex 70407373207730726421".to_owned(),
                "70407373207730726421".to_owned(),
            ),
            ("p%40ss%20w0rd%21".to_owned(), "p%40ss%20w0rd%21".to_owned()),
            (
                format!("Authorization: Basic {}", b64.encode("admin:p@ss w0rd!")),
                b64.encode("admin:p@ss w0rd!"),
            ),
        ] {
            let out = redact_str(&text, &list);
            assert!(!out.contains(&leaked), "{out}");
            assert!(out.contains("«cred:lab»"), "{out}");
        }
        // Short secrets: exact match only.
        assert_eq!(scrub_list(&Secret::new("ab"), "l", "u", "").len(), 1);
        assert!(scrub_list(&Secret::new(""), "l", "u", "").is_empty());
        assert!(!format!("{list:?}").contains("p@ss"));
    }

    /// QA S6: JSON (`\"`, `\\`), XML entity, lower-case percent and
    /// form (`+`) encodings, and regex/format metacharacters.
    #[test]
    fn scrub_covers_escaped_forms_and_metacharacters() {
        let s = Secret::new(r#"a"b\c<d>&e' f{0}.*$^"#);
        let list = scrub_list(&s, "lab", "", "");
        for leaked in [
            r#"a\"b\\c<d>&e' f{0}.*$^"#,
            "a\"b\\c&lt;d&gt;&amp;e' f{0}.*$^",
            "a&quot;b\\c&lt;d&gt;&amp;e&apos; f{0}.*$^",
            "a%22b%5cc%3cd%3e%26e%27%20f%7b0%7d.%2a%24%5e",
            "a%22b%5Cc%3Cd%3E%26e%27+f%7B0%7D.%2A%24%5E",
            r#"a"b\c<d>&e' f{0}.*$^"#,
        ] {
            let text = format!("x {leaked} y");
            let out = redact_str(&text, &list);
            assert_eq!(out, "x «cred:lab» y", "{leaked}");
        }
        // Metacharacters are literal, not patterns.
        assert_eq!(
            redact_str("abc.*", &scrub_list(&Secret::new(".*$^"), "l", "", "")),
            "abc.*"
        );
    }

    /// QA-180: every byte percent-encoded, in either case.
    #[test]
    fn scrub_covers_fully_percent_encoded_secrets() {
        let list = scrub_list(&Secret::new("CaNaRy-Zx9"), "l", "", "");
        for leaked in [
            "%43%61%4E%61%52%79%2D%5A%78%39",
            "%43%61%4e%61%52%79%2d%5a%78%39",
        ] {
            assert_eq!(
                redact_str(&format!("q={leaked}&x"), &list),
                "q=«cred:l»&x",
                "{leaked}"
            );
        }
    }

    /// QA S7: nxc prints an `LM:NT` hash as its NT half only
    /// (`CORP\alice:<NT>`); each half (either letter case) is scrubbed,
    /// and the whole pair still wins where it appears.
    #[test]
    fn an_lm_nt_hash_is_scrubbed_half_by_half() {
        let lm = "aad3b435b51404eeaad3b435b51404ee";
        let nt = "8846F7EAEE8FB117AD06BDD830B7586C";
        let list = scrub_list(&Secret::new(format!("{lm}:{nt}")), "h", "alice", "CORP");
        for (text, want) in [
            (
                format!("[+] CORP\\alice:{nt} (Pwn3d!)"),
                "[+] CORP\\alice:«cred:h» (Pwn3d!)",
            ),
            (format!("nt {}", nt.to_ascii_lowercase()), "nt «cred:h»"),
            (format!("lm {}", lm.to_ascii_uppercase()), "lm «cred:h»"),
            (format!("pair {lm}:{nt}."), "pair «cred:h»."),
        ] {
            assert_eq!(redact_str(&text, &list), want, "{text}");
        }
        // A bare NT hash in the other case too.
        let list = scrub_list(&Secret::new(nt), "h", "", "");
        assert_eq!(
            redact_str(&format!("x {} y", nt.to_ascii_lowercase()), &list),
            "x «cred:h» y"
        );
        // Not hash-shaped: no extra forms (a password with a colon).
        assert_eq!(hash_parts("pass:word"), Vec::<&str>::new());
    }

    /// QA S6: a secret with a line break (only possible through a
    /// hand-made keychain entry: the form and `validate` refuse it) is
    /// still scrubbed line by line.
    #[test]
    fn a_multi_line_secret_is_scrubbed_per_line() {
        let list = scrub_list(&Secret::new("first-half\nsecond-half"), "l", "", "");
        for line in ["got first-half", "second-half here"] {
            assert!(redact_str(line, &list).contains("«cred:l»"), "{line}");
        }
    }

    #[test]
    fn secret_files_are_private_tracked_and_wiped() {
        let dir = tempfile::tempdir().unwrap();
        let before = live_files();
        let p = write_file(dir.path(), "cred-t1", &Secret::new("CANARY")).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"CANARY");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(live_files() > before);
        // Never through an existing path.
        assert!(write_file(dir.path(), "cred-t1", &Secret::new("x")).is_err());
        remove_file(&p);
        assert!(!p.exists());
        let q = write_file(dir.path(), "cred-t2", &Secret::new("CANARY")).unwrap();
        assert!(wipe_live_files() >= 1);
        assert!(!q.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_symlink_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere");
        std::os::unix::fs::symlink(&target, dir.path().join("cred-x")).unwrap();
        assert!(write_file(dir.path(), "cred-x", &Secret::new("s")).is_err());
        assert!(!target.exists());
    }
}
