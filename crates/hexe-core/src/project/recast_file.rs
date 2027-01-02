//! `<project>/recast.json`: the Recast tabs of a project.
//!
//! ```json
//! {"format": "hexe.recast", "version": 2, "set": { …RecastSet… }}
//! ```
//!
//! Message bytes are base64 inside [`RecastSet`]'s own serde form
//! (`recast/persist.rs`). A large response keeps only its head here, with
//! its size and the history row holding it whole (`recast::compact`,
//! QA-2324); a file with whole bodies still loads and is written compact
//! on its next save. The file is written atomically and owner-only
//! (0600) and is at most [`MAX_RECAST_FILE`] bytes both ways: a larger
//! file is refused on load (and left alone), a larger set is refused on
//! save, so hexe never writes a file it would not read back. A file that
//! does not parse is set aside as `recast.json.bad`.
//!
//! **Before the Recast rename** (the tool was called Repeater) the file was
//! `repeater.json` with the format `hexe.repeater`. [`load`] reads
//! `recast.json` if it exists, else the old `repeater.json` next to it;
//! the old format tag is read.
//! Saves always write `recast.json` with [`FORMAT`]. The old file is never
//! modified or deleted (an older hexe still finds its tabs there, and no
//! save can lose them); once `recast.json` exists it wins and the old file
//! is ignored, so it can be deleted by hand. A corrupt old file is set
//! aside under its own name (`repeater.json.bad`).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fsutil::{self, ReadError};
use crate::http::HttpMessage;
use crate::recast::RecastSet;

/// The file's name inside a project directory.
pub const RECAST_FILE: &str = "recast.json";
/// The file's name before the Repeater → Recast rename: read when
/// [`RECAST_FILE`] is missing, never written, never deleted.
pub const LEGACY_RECAST_FILE: &str = "repeater.json";
/// The `format` value of the file.
pub const FORMAT: &str = "hexe.recast";
/// Older `format` value, read but never written (the next save writes
/// [`FORMAT`]): `hexe.repeater` (before the Repeater → Recast rename).
pub const LEGACY_FORMATS: [&str; 1] = ["hexe.repeater"];
/// The newest file version. Version 3 says where the variables are that
/// the user wrote (`recast::persist`); it is written only for a set that
/// has some, so an older hexe still reads every other file. In a file
/// without that, every `{{name}}` is text. Version 2 (Q3) adds Recast groups
/// and the tabs' original bytes; a version-1 file reads as version 2 with
/// no groups. An older hexe refuses a version-2 file as too new (and saves
/// nothing over it), so it can never drop the groups silently.
pub const VERSION: u32 = 3;
/// The version of a file in which no request has a variable.
const VERSION_PLAIN: u32 = 2;
/// Largest file read or written (bytes).
pub const MAX_RECAST_FILE: u64 = 64 * 1024 * 1024;
/// Most entries (tabs, history items and redirect hops together) read or
/// written. The byte cap alone lets a hostile file of millions of empty
/// tabs allocate gigabytes; no hand-driven session gets near this.
pub const MAX_ENTRIES: usize = 100_000;

/// The entries [`MAX_ENTRIES`] counts in `set`.
pub fn entries(set: &RecastSet) -> usize {
    let tabs: usize = set
        .tabs()
        .iter()
        .map(|t| {
            1 + t
                .history()
                .iter()
                .map(|h| 1 + h.redirects.len())
                .sum::<usize>()
        })
        .sum();
    // Q3: each group, member and capture is one entry too.
    let groups: usize = set
        .groups()
        .iter()
        .map(|g| {
            1 + g
                .members()
                .iter()
                .map(|m| 1 + m.captures.len())
                .sum::<usize>()
        })
        .sum();
    tabs + groups
}

/// The version `set` is written as.
fn version_of(set: &RecastSet) -> u32 {
    let has = |m: &HttpMessage| !m.variables().is_empty();
    let some = |m: &Option<HttpMessage>| m.as_ref().is_some_and(has);
    let used = set.tabs().iter().any(|t| {
        has(t.draft())
            || t.original().is_some_and(has)
            || t.history().iter().any(|h| {
                has(&h.request)
                    || some(&h.template)
                    || some(&h.written)
                    || some(&h.unhooked)
                    || h.redirects
                        .iter()
                        .any(|r| has(&r.request) || some(&r.unhooked) || some(&r.written))
            })
    });
    if used {
        VERSION
    } else {
        VERSION_PLAIN
    }
}

#[derive(Serialize)]
struct Out<'a> {
    format: &'a str,
    version: u32,
    set: &'a RecastSet,
}

#[derive(Deserialize)]
struct In {
    set: RecastSet,
}

/// Why the Recast file could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecastFileError {
    /// Larger than [`MAX_RECAST_FILE`] (bytes).
    TooLarge(u64),
    /// More than [`MAX_ENTRIES`] tabs, history items and hops (saving;
    /// a file with more is corrupt).
    TooMany(usize),
    /// Written by a newer hexe.
    TooNew(u32),
    /// Not a Recast file: the parser's message.
    Corrupt(String),
    /// An I/O error.
    Io(String),
}

impl fmt::Display for RecastFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(n) => write!(
                f,
                "{n} bytes, more than the {} MiB limit",
                MAX_RECAST_FILE / (1024 * 1024)
            ),
            Self::TooMany(n) => write!(
                f,
                "{n} tabs and history entries, more than the {MAX_ENTRIES} limit"
            ),
            Self::TooNew(v) => write!(f, "version {v} is newer than this hexe ({VERSION})"),
            Self::Corrupt(e) => write!(f, "not a Recast file: {e}"),
            Self::Io(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for RecastFileError {}

/// What loading found.
#[derive(Debug)]
pub enum Loaded {
    /// No file yet.
    Missing,
    /// The saved tabs.
    Tabs(RecastSet),
    /// The file did not parse; it was moved here and Recast starts empty.
    SetAside {
        /// Why it did not parse.
        error: RecastFileError,
        /// Where it went (`recast.json.bad`).
        moved_to: PathBuf,
    },
}

/// Decodes file contents.
pub fn decode(bytes: &[u8]) -> Result<RecastSet, RecastFileError> {
    if bytes.len() as u64 > MAX_RECAST_FILE {
        return Err(RecastFileError::TooLarge(bytes.len() as u64));
    }
    let short =
        |e: serde_json::Error| RecastFileError::Corrupt(e.to_string().chars().take(160).collect());
    // The header first, so a newer version is refused (kept) rather than
    // set aside as corrupt for having fields this build does not know.
    #[derive(Deserialize)]
    struct Header {
        format: String,
        version: u32,
    }
    let header: Header = serde_json::from_slice(bytes).map_err(short)?;
    if header.format != FORMAT && !LEGACY_FORMATS.contains(&header.format.as_str()) {
        return Err(RecastFileError::Corrupt(format!(
            "format {:?}",
            header.format.chars().take(40).collect::<String>()
        )));
    }
    if header.version > VERSION {
        return Err(RecastFileError::TooNew(header.version));
    }
    let file: In = crate::recast::with_entry_budget(MAX_ENTRIES, || {
        serde_json::from_slice(bytes).map_err(short)
    })?;
    Ok(file.set)
}

/// Encodes `set` as file contents; refused above [`MAX_RECAST_FILE`] or
/// [`MAX_ENTRIES`], so hexe never writes a file it would not read back.
pub fn encode(set: &RecastSet) -> Result<Vec<u8>, RecastFileError> {
    let n = entries(set);
    if n > MAX_ENTRIES {
        return Err(RecastFileError::TooMany(n));
    }
    // QA-2324: large response bodies are kept by reference to their
    // history row, never inline (`recast::compact`).
    let compact = crate::recast::compact::compact(set);
    let bytes = serde_json::to_vec(&Out {
        format: FORMAT,
        version: version_of(&compact),
        set: &compact,
    })
    .map_err(|e| RecastFileError::Io(e.to_string()))?;
    if bytes.len() as u64 > MAX_RECAST_FILE {
        return Err(RecastFileError::TooLarge(bytes.len() as u64));
    }
    Ok(bytes)
}

/// Loads `path`, or when it does not exist the [`LEGACY_RECAST_FILE`] in
/// the same directory (see the module docs). A corrupt file is set aside
/// ([`Loaded::SetAside`]); a file that is too large, from a newer hexe or
/// unreadable is an error and left where it is (the caller must then not
/// save over it).
pub fn load(path: &Path) -> Result<Loaded, RecastFileError> {
    match load_one(path)? {
        Loaded::Missing => match path.parent() {
            Some(dir) if path.file_name() != Some(LEGACY_RECAST_FILE.as_ref()) => {
                load_one(&dir.join(LEGACY_RECAST_FILE))
            }
            _ => Ok(Loaded::Missing),
        },
        found => Ok(found),
    }
}

/// [`load`] for exactly `path`, without the legacy fallback.
fn load_one(path: &Path) -> Result<Loaded, RecastFileError> {
    let bytes = match fsutil::read_bounded(path, MAX_RECAST_FILE) {
        Ok(b) => b,
        Err(ReadError::NotFound) => return Ok(Loaded::Missing),
        Err(ReadError::TooLarge(n)) => return Err(RecastFileError::TooLarge(n)),
        Err(ReadError::NotAFile) => return Err(RecastFileError::Io("not a regular file".into())),
        Err(ReadError::Io(e)) => return Err(RecastFileError::Io(e.to_string())),
    };
    match decode(&bytes) {
        Ok(set) => Ok(Loaded::Tabs(set)),
        Err(error @ RecastFileError::Corrupt(_)) => {
            let moved_to =
                fsutil::quarantine(path).map_err(|e| RecastFileError::Io(e.to_string()))?;
            Ok(Loaded::SetAside { error, moved_to })
        }
        Err(e) => Err(e),
    }
}

/// Writes already [`encode`]d contents to `path` (atomic, 0600).
pub fn write(path: &Path, bytes: &[u8]) -> Result<(), RecastFileError> {
    fsutil::write_atomic(path, bytes).map_err(|e| RecastFileError::Io(e.to_string()))
}

/// [`encode`] then [`write`].
pub fn save(path: &Path, set: &RecastSet) -> Result<(), RecastFileError> {
    write(path, &encode(set)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpMessage;
    use crate::net::{Scheme, Target};

    fn sample() -> RecastSet {
        let mut set = RecastSet::new();
        set.open_message(
            HttpMessage::request(b"GET /a HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
            Target::new(Scheme::Https, "a.test".to_owned(), 443),
        );
        let b = set.open_blank();
        set.rename(b, Some("mine".into()));
        set
    }

    /// Playtest #10 (QA-2324): one 20 MB response left an 11 MB file that
    /// is re-read on open. The body is kept by reference to its history
    /// row now: the file stays small, reopening reads it fast, and the
    /// attempt still knows its status, size and row.
    #[test]
    fn a_20_mb_response_is_kept_by_reference_and_the_file_stays_small() {
        use crate::recast::{HistoryItem, RecastTab};
        let target = Target::new(Scheme::Http, "a.test".to_owned(), 80);
        let request = HttpMessage::request(b"GET /big HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec());
        let n = 20 * 1024 * 1024;
        let mut raw = format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n").into_bytes();
        raw.resize(raw.len() + n, b'z');
        let mut item = HistoryItem::new(
            std::time::SystemTime::now(),
            target.clone(),
            request.clone(),
        );
        item.response = Some(HttpMessage::response(raw));
        item.history_rows = vec![4242];
        let mut tab = RecastTab::from_message(request, target);
        tab.push_item(item);
        let mut set = RecastSet::new();
        set.open(tab);
        let bytes = encode(&set).unwrap();
        assert!(bytes.len() < 16 * 1024, "{} bytes", bytes.len());
        let start = crate::test_clock::Work::start();
        let back = decode(&bytes).unwrap();
        assert!(start.cpu() < std::time::Duration::from_secs(1));
        let item = &back.tabs()[0].history()[0];
        let marker = item.response_not_kept.unwrap();
        assert_eq!(marker.row, Some(4242));
        assert!(marker.len > n as u64);
        assert_eq!(
            item.response.as_ref().and_then(HttpMessage::status_code),
            Some(200)
        );
        assert_eq!(item.final_row(), Some(4242));
        // Saving again keeps it small (no read-back happened).
        assert!(encode(&back).unwrap().len() <= bytes.len() + 64);
        // Read back from the row: whole again in memory.
        let mut set = back;
        let id = set.tabs()[0].id();
        let whole = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\nzzz".to_vec());
        let restored = set
            .tab_mut(id)
            .is_some_and(|t| t.restore_response(4242, whole.clone()));
        assert!(restored);
        assert_eq!(set.tabs()[0].history()[0].response.as_ref(), Some(&whole));
        assert!(set.tabs()[0].shown_not_kept().is_none());
    }

    /// A version-2 file written before QA-2324 (whole bodies inline) still
    /// loads as it is, and is written compact on its next save.
    #[test]
    fn an_older_v2_file_with_inline_bodies_loads_and_saves_compact() {
        use crate::recast::{HistoryItem, RecastTab};
        let target = Target::new(Scheme::Http, "a.test".to_owned(), 80);
        let request = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec());
        let mut raw = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        raw.resize(raw.len() + 200 * 1024, b'y');
        let mut item = HistoryItem::new(
            std::time::SystemTime::now(),
            target.clone(),
            request.clone(),
        );
        item.response = Some(HttpMessage::response(raw.clone()));
        let mut tab = RecastTab::from_message(request, target);
        tab.push_item(item);
        let mut set = RecastSet::new();
        set.open(tab);
        // The old writer: the set as is, no compaction.
        let old = serde_json::to_vec(&Out {
            format: FORMAT,
            version: VERSION,
            set: &set,
        })
        .unwrap();
        assert!(old.len() > 200 * 1024);
        let loaded = decode(&old).unwrap();
        let item = &loaded.tabs()[0].history()[0];
        assert_eq!(
            item.response.as_ref().map(HttpMessage::len),
            Some(raw.len())
        );
        assert!(item.response_not_kept.is_none());
        let new = encode(&loaded).unwrap();
        assert!(new.len() < 16 * 1024, "{}", new.len());
        // No row was recorded: the marker says so (honestly not kept).
        let again = decode(&new).unwrap();
        assert_eq!(
            again.tabs()[0].history()[0].response_not_kept.unwrap().row,
            None
        );
    }

    #[test]
    fn round_trip_keeps_tabs_bytes_names_and_targets() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join(RECAST_FILE);
        let set = sample();
        save(&p, &set)?;
        let Loaded::Tabs(back) = load(&p)? else {
            panic!("expected tabs");
        };
        assert_eq!(back.len(), 2);
        let a = &back.tabs()[0];
        assert_eq!(a.request().as_bytes(), set.tabs()[0].request().as_bytes());
        assert_eq!(a.target(), set.tabs()[0].target());
        assert_eq!(back.tabs()[1].title(), "mine");
        assert_eq!(back.active_id(), set.active_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
        }
        Ok(())
    }

    #[test]
    fn a_missing_file_is_no_tabs() -> Result<(), RecastFileError> {
        let dir = tempfile::tempdir().map_err(|e| RecastFileError::Io(e.to_string()))?;
        assert!(matches!(
            load(&dir.path().join(RECAST_FILE))?,
            Loaded::Missing
        ));
        Ok(())
    }

    #[test]
    fn a_corrupt_file_is_set_aside() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join(RECAST_FILE);
        for junk in [
            &b"{not json"[..],
            b"[]",
            b"{\"format\":\"x\",\"version\":1,\"set\":{}}",
        ] {
            std::fs::write(&p, junk)?;
            let Loaded::SetAside { moved_to, .. } = load(&p)? else {
                panic!("expected set aside for {junk:?}");
            };
            assert!(!p.exists());
            assert_eq!(std::fs::read(&moved_to)?, junk);
        }
        // Bad base64 inside an otherwise valid file is corrupt too.
        std::fs::write(
            &p,
            br#"{"format":"hexe.recast","version":1,"set":{"tabs":[{"id":1,"request":"!!"}]}}"#,
        )?;
        assert!(matches!(load(&p)?, Loaded::SetAside { .. }));
        Ok(())
    }

    /// A file saved before the Repeater → Recast rename (`hexe.repeater`)
    /// still loads; saves write the new tag.
    #[test]
    fn a_pre_rename_file_still_loads() {
        for tag in ["hexe.repeater", "hexe.recast"] {
            let file = format!(
                r#"{{"format":"{tag}","version":1,"set":{{"tabs":[{{"id":1,"request":""}}]}}}}"#
            );
            assert!(
                matches!(decode(file.as_bytes()), Ok(ref s) if s.len() == 1),
                "{tag}"
            );
        }
        let back = encode(&RecastSet::default()).map(String::from_utf8);
        assert!(matches!(back, Ok(Ok(ref t)) if t.contains(r#""format":"hexe.recast""#)));
    }

    /// A project from before the Repeater → Recast rename: `repeater.json`
    /// is read when `recast.json` is missing, saves go to `recast.json`,
    /// the old file stays untouched and is ignored from then on.
    #[test]
    fn an_old_repeater_json_is_read_and_kept() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let new = dir.path().join(RECAST_FILE);
        let old = dir.path().join(LEGACY_RECAST_FILE);
        // An old file as saved by the last Repeater build.
        let mut old_set = RecastSet::new();
        let id = old_set.open_blank();
        old_set.rename(id, Some("old".into()));
        let old_bytes = String::from_utf8(encode(&old_set)?)?
            .replace(r#""format":"hexe.recast""#, r#""format":"hexe.repeater""#);
        assert!(old_bytes.contains("hexe.repeater"));
        std::fs::write(&old, &old_bytes)?;
        let Loaded::Tabs(set) = load(&new)? else {
            panic!("expected the old tabs");
        };
        assert_eq!(set.len(), 1);
        assert_eq!(set.tabs()[0].title(), "old");
        // Saving writes the new file only.
        save(&new, &sample())?;
        assert_eq!(std::fs::read(&old)?, old_bytes.as_bytes());
        let Loaded::Tabs(back) = load(&new)? else {
            panic!("expected the new tabs");
        };
        assert_eq!(back.len(), 2, "recast.json wins once it exists");
        Ok(())
    }

    /// A corrupt old file is set aside under its own name.
    #[test]
    fn a_corrupt_old_repeater_json_is_set_aside() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let old = dir.path().join(LEGACY_RECAST_FILE);
        std::fs::write(&old, b"{not json")?;
        let Loaded::SetAside { moved_to, .. } = load(&dir.path().join(RECAST_FILE))? else {
            panic!("expected set aside");
        };
        assert_eq!(moved_to, dir.path().join("repeater.json.bad"));
        assert!(!old.exists());
        Ok(())
    }

    #[test]
    fn a_file_with_too_many_entries_is_corrupt_not_allocated() {
        // V0 review: 64 MiB of `{"id":1,"request":""}` is ~3 million tabs
        // (gigabytes in memory); the decode now stops at the budget.
        let tab = r#"{"id":1,"request":""}"#;
        let many = vec![tab; MAX_ENTRIES + 1].join(",");
        let file = format!(r#"{{"format":"hexe.recast","version":1,"set":{{"tabs":[{many}]}}}}"#);
        assert!(matches!(
            decode(file.as_bytes()),
            Err(RecastFileError::Corrupt(ref e)) if e.contains("too many entries")
        ));
        // History items count too, across tabs.
        let item = r#"{"at":{"secs_since_epoch":0,"nanos_since_epoch":0},"target":{"scheme":"http","host":"h","port":80},"request":""}"#;
        let hist = vec![item; MAX_ENTRIES / 2].join(",");
        let t = format!(r#"{{"id":1,"request":"","history":[{hist}]}}"#);
        let file = format!(r#"{{"format":"hexe.recast","version":1,"set":{{"tabs":[{t},{t}]}}}}"#);
        assert!(matches!(
            decode(file.as_bytes()),
            Err(RecastFileError::Corrupt(ref e)) if e.contains("too many entries")
        ));
        // At the budget it loads; the budget does not leak into later
        // decodes on this thread.
        let ok = [tab; 3].join(",");
        let file = format!(r#"{{"format":"hexe.recast","version":1,"set":{{"tabs":[{ok}]}}}}"#);
        assert!(matches!(decode(file.as_bytes()), Ok(ref s) if s.len() == 3));
    }

    #[test]
    fn a_set_with_too_many_entries_is_not_saved() {
        let mut set = RecastSet::new();
        for _ in 0..=MAX_ENTRIES {
            set.open_blank();
        }
        assert_eq!(
            encode(&set).err(),
            Some(RecastFileError::TooMany(MAX_ENTRIES + 1))
        );
    }

    /// What the user wrote is a variable after a restart too, and what came
    /// with a request is text; a file of an older hexe (no `vars`) says
    /// nothing about who wrote a name, so there every name is text.
    #[test]
    fn a_file_keeps_which_names_the_user_wrote() {
        let text = "GET /?a={{password}} HTTP/1.1\r\nHost: a.test\r\n\r\n";
        let target = Target::new(Scheme::Https, "a.test".to_owned(), 443);
        let names = |t: &crate::recast::RecastTab| -> Vec<String> {
            let found = t.request().variables();
            found.iter().map(|p| p.name.to_owned()).collect()
        };
        let mut set = RecastSet::new();
        set.open_message(HttpMessage::request(text), target.clone());
        let plain = String::from_utf8(encode(&set).unwrap()).unwrap();
        assert!(plain.contains(r#""version":2"#), "{plain}");
        assert!(names(&decode(plain.as_bytes()).unwrap().tabs()[0]).is_empty());

        let mut mine = crate::recast::RecastTab::from_message(
            HttpMessage::request(text).typed(),
            target.clone(),
        );
        // An attempt whose variable was filled: its request as written.
        let mut item = crate::recast::HistoryItem::new(
            std::time::SystemTime::now(),
            target,
            HttpMessage::request("GET /?a=hunter2 HTTP/1.1\r\nHost: a.test\r\n\r\n"),
        );
        item.written = Some(HttpMessage::request(text).typed());
        mine.push_item(item);
        set.open(mine);
        let file = String::from_utf8(encode(&set).unwrap()).unwrap();
        assert!(file.contains(r#""version":3"#), "{file}");
        let mut back = decode(file.as_bytes()).unwrap();
        assert!(names(&back.tabs()[0]).is_empty());
        assert_eq!(names(&back.tabs()[1]), ["password"]);
        let id = back.tabs()[1].id();
        assert!(back.tab_mut(id).unwrap().show(Some(0)));
        assert_eq!(names(back.tab(id).unwrap()), ["password"]);

        // The same tabs from an older hexe.
        let old = file
            .replace(r#","vars":[[8,20]]}"#, "")
            .replace(r#"{"bytes":"#, "");
        let old = old.replace(r#""version":3"#, r#""version":2"#);
        assert!(!old.contains("vars"), "{old}");
        let back = decode(old.as_bytes()).unwrap();
        assert!(back.tabs().iter().all(|t| names(t).is_empty()));
        // Spans a damaged file holds are cut to the request.
        let odd = file.replace("[[8,20]]", "[[9999,3],[0,99999]]");
        assert_eq!(
            names(&decode(odd.as_bytes()).unwrap().tabs()[1]),
            ["password"]
        );
    }

    /// Q3: groups are saved as version 2; a version-1 file still loads
    /// (no groups); the next version up is refused and left alone, which is
    /// how an older hexe treats this build's files (it never drops groups).
    #[test]
    fn groups_bump_the_version_and_old_files_still_load() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::recast::GroupMode;
        let mut set = sample();
        let id = set.tabs()[0].id();
        let g = set.new_group(Some("login flow"), GroupMode::SequenceOneConnection)?;
        set.add_to_group(g, id)?;
        let bytes = encode(&set)?;
        let text = String::from_utf8(bytes.clone())?;
        assert!(text.contains(r#""version":2"#), "{text}");
        let back = decode(&bytes)?;
        assert_eq!(
            back.group_of(id).map(|g| g.name().to_owned()),
            Some("login flow".into())
        );
        // A version-1 file (no groups) reads as version 2 with no groups.
        let v1 = r#"{"format":"hexe.recast","version":1,"set":{"tabs":[{"id":1,"request":""}]}}"#;
        let old = decode(v1.as_bytes())?;
        assert_eq!(old.len(), 1);
        assert!(old.groups().is_empty());
        // What an older build sees in our file: a newer version, refused.
        let next = text.replace(r#""version":2"#, r#""version":4"#);
        assert_eq!(
            decode(next.as_bytes()).err(),
            Some(RecastFileError::TooNew(4))
        );
        // Groups count toward the entry budget.
        let n = entries(&set);
        assert_eq!(n, entries(&sample()) + 2, "a group and its member");
        Ok(())
    }

    #[test]
    fn a_newer_or_oversized_file_is_refused_and_kept() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join(RECAST_FILE);
        std::fs::write(
            &p,
            br#"{"format":"hexe.recast","version":7,"set":{"new":1}}"#,
        )?;
        assert_eq!(load(&p).err(), Some(RecastFileError::TooNew(7)));
        assert!(p.exists());
        let f = std::fs::File::create(&p)?;
        f.set_len(MAX_RECAST_FILE + 1)?;
        assert!(matches!(load(&p), Err(RecastFileError::TooLarge(_))));
        assert!(p.exists());
        Ok(())
    }

    proptest::proptest! {
        /// A saved file with a piece replaced: tabs or an error, never a
        /// panic, and the tabs can be saved again.
        #[test]
        fn a_damaged_file_is_read_without_a_panic(
            at in 0usize..4096,
            len in 0usize..64,
            with in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..16),
        ) {
            let mut bytes = encode(&sample()).unwrap();
            let at = at % (bytes.len() + 1);
            let end = (at + len).min(bytes.len());
            bytes.splice(at..end, with);
            if let Ok(set) = decode(&bytes) {
                proptest::prop_assert!(encode(&set).is_ok());
            }
        }
    }
}
