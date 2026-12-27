//! Editing `config.toml` in place (J5 Settings, R2/R3 "Save as default";
//! `docs/ux/settings.md` §6).
//!
//! An edit changes **only the bytes of the edited key**: values are replaced
//! inside their span (the trailing `# comment` and the comment lines above
//! stay), a removed key takes only its own line, and a new key goes at the
//! end of its table (or under a new header at the end of the file). Keys in
//! inline tables and dotted keys are edited where they are. The spans come
//! from a `toml_edit` parse of the current text; a file that does not parse
//! is never rewritten. A renamed table ([`super::LEGACY_SECTIONS`]) is
//! edited where the loader reads it: an `[oracle]` key in a file that only
//! has the old `[collaborator]` is found there, and the edit first renames
//! that header to `[oracle]` (just the name's bytes); with both tables in
//! the file, `[oracle]` is edited and `[collaborator]` left alone.
//!
//! [`write`] is the whole pipeline for one edit (blocking: call it off the
//! UI thread) of `config.toml` or, for the keymap editor (J2),
//! `keymap.toml` ([`ConfigFile`]): read the file (1 MiB cap, UTF-8, regular file, symlinks
//! followed, a dangling link refused), check the key still holds what the
//! UI saw (`expect`, a per-key conflict check), apply the edit, dry-run the
//! real loader ([`super::from_sources`]) on the candidate and refuse it if
//! it fails or adds a warning, then replace the file atomically (temp file
//! in the same directory, `sync_all`, rename, permissions kept; a new file
//! is created `0600` with a header comment).

use std::fmt;
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::{from_sources, ConfigError, Sources, CONFIG_FILE, MAX_FILE_BYTES};

/// The header of a `config.toml` created by the first Settings change.
pub const NEW_FILE_HEADER: &str = "# hexe settings. Only keys that differ from the defaults;\n\
                                   # see hexe --print-default-config for every key.\n";

/// The header of a `keymap.toml` created by the first keymap editor change
/// (J2).
pub const NEW_KEYMAP_HEADER: &str =
    "# hexe key bindings. Only bindings that differ from the defaults;\n\
     # see docs/KEYBINDINGS.md, or press ? in hexe, for every key.\n";

/// Which file an edit is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfigFile {
    /// `config.toml`
    Config,
    /// `keymap.toml` (the keymap editor, J2).
    Keymap,
}

impl ConfigFile {
    /// The file name in the config directory.
    pub fn name(self) -> &'static str {
        match self {
            ConfigFile::Config => CONFIG_FILE,
            ConfigFile::Keymap => super::KEYMAP_FILE,
        }
    }

    /// The comment a file created by its first change starts with.
    fn header(self) -> &'static str {
        match self {
            ConfigFile::Config => NEW_FILE_HEADER,
            ConfigFile::Keymap => NEW_KEYMAP_HEADER,
        }
    }

    /// Why a write to this file without write permission is refused.
    pub fn read_only_reason(self) -> &'static str {
        match self {
            ConfigFile::Config => READ_ONLY_FILE,
            ConfigFile::Keymap => READ_ONLY_KEYMAP,
        }
    }
}

/// A value to write.
#[derive(Clone, PartialEq)]
pub enum EditValue {
    /// `true` / `false`
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A string.
    Str(String),
    /// TOML text written as is (an undo restoring what the file held, a
    /// typed number the loader should judge); the dry run rejects text
    /// that is not a value.
    Raw(String),
    /// TOML text of an array, written with its line breaks and comments
    /// (`[upstream_proxy] rules`, where a comment belongs to a rule). Text
    /// that is not one array is treated as [`Self::Raw`].
    Lines(String),
}

impl fmt::Debug for EditValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditValue::Bool(b) => write!(f, "Bool({b})"),
            EditValue::Int(i) => write!(f, "Int({i})"),
            EditValue::Float(x) => write!(f, "Float({x})"),
            // Strings may be secrets (an Oracle token): never logged.
            EditValue::Str(s) => write!(f, "Str(<{} bytes>)", s.len()),
            EditValue::Raw(s) => write!(f, "Raw(<{} bytes>)", s.len()),
            EditValue::Lines(s) => write!(f, "Lines(<{} bytes>)", s.len()),
        }
    }
}

impl EditValue {
    /// The TOML text of the value (`"dark"`, `3`, `0.75`).
    pub fn repr(&self) -> String {
        match self {
            EditValue::Bool(b) => toml_edit::Value::from(*b).to_string(),
            EditValue::Int(i) => toml_edit::Value::from(*i).to_string(),
            EditValue::Float(x) => toml_edit::Value::from(*x).to_string(),
            EditValue::Str(s) => basic_string(s),
            // One value by its own parse, so it cannot add keys either.
            EditValue::Lines(s) => match s.trim().parse::<toml_edit::Value>() {
                Ok(toml_edit::Value::Array(_)) => s.trim().to_owned(),
                _ => EditValue::Raw(s.clone()).repr(),
            },
            // One line only: a raw value never adds keys or tables. A
            // value written over several lines (an array of keys, one per
            // line, as an undo restores it) is put on one line (QA-261).
            EditValue::Raw(s) => one_line_value(s)
                .unwrap_or_else(|| s.lines().next().unwrap_or_default().trim().to_owned()),
        }
    }
}

/// `raw` as one line when it spans several and is one TOML value (an array
/// or inline table split over lines, comments inside dropped); `None` when
/// it is one line already, is not a single value, or cannot be put on one
/// line (a multi-line string).
fn one_line_value(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.contains('\n') {
        return None;
    }
    let mut value: toml_edit::Value = raw.parse().ok()?;
    flatten_value(&mut value);
    value.decor_mut().clear();
    let out = value.to_string();
    let out = out.trim();
    (!out.contains('\n') && !out.contains('\r')).then(|| out.to_owned())
}

/// Removes the line breaks and comments between the parts of `value`
/// (recursively).
fn flatten_value(value: &mut toml_edit::Value) {
    match value {
        toml_edit::Value::Array(a) => {
            for v in a.iter_mut() {
                flatten_value(v);
            }
            a.fmt();
        }
        toml_edit::Value::InlineTable(t) => {
            for (_, v) in t.iter_mut() {
                flatten_value(v);
            }
            t.fmt();
        }
        _ => {}
    }
}

/// `s` as a one-line TOML basic string: quotes, backslashes and control
/// characters are escaped, and so are invisible and bidi characters, so
/// the file shows what the value holds (U+202E cannot reorder the line).
pub fn basic_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() || invisible(c) => {
                let n = u32::from(c);
                // `\uXXXX` holds four digits only: U+E0041 needs `\U`.
                if n > 0xffff {
                    out.push_str(&format!("\\U{n:08X}"));
                } else {
                    out.push_str(&format!("\\u{n:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Characters that draw nothing or reorder/break a line in an editor:
/// zero-width and bidi marks (incl. U+061C), line/paragraph separators,
/// the soft hyphen, interlinear annotations and tag characters.
fn invisible(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00ad
            | 0x061c
            | 0x180e
            | 0x200b..=0x200f
            | 0x2028..=0x202e
            | 0x2060..=0x2069
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0xe0000..=0xe007f
    )
}

/// What an edit does to its key.
#[derive(Debug, Clone, PartialEq)]
pub enum EditOp {
    /// Write this value.
    Set(EditValue),
    /// Remove the key (reset to default).
    Remove,
    /// Put a removed key's own line back where it was, with its trailing
    /// comment (the undo of a removal, QA-208). Like [`EditOp::Set`] of the
    /// restored value, but when the key is absent it is placed among its
    /// former neighbours instead of appended to the table's end, and its
    /// line (value and comment) is written verbatim. The dry run and the
    /// verification still judge the value, so the verbatim line can never add
    /// another key. Boxed: it is far larger than the other variants and rare.
    Restore(Box<RestoreLine>),
}

/// How to put a removed key's own line back (see [`EditOp::Restore`]): the
/// line as it was ([`Self::line`], no line ending) and the keys it sat
/// between in its table, by which it is placed again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreLine {
    /// The raw value, as [`EditValue::Raw`], for the dry run and verify.
    pub value: String,
    /// The whole original line (dotted key, value, trailing comment).
    pub line: String,
    /// The key just before it in the same table (`None`: it was first).
    pub after: Option<String>,
    /// The key just after it in the same table (`None`: it was last).
    pub before: Option<String>,
}

/// One key change in a config file.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEdit {
    /// The table holding the key (`["render", "pdf"]`; empty: the root).
    pub path: Vec<String>,
    /// The key.
    pub key: String,
    /// The change.
    pub op: EditOp,
}

impl KeyEdit {
    /// Sets `path`/`key` to `value`.
    pub fn set(path: &[&str], key: &str, value: EditValue) -> Self {
        Self {
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            key: key.to_owned(),
            op: EditOp::Set(value),
        }
    }

    /// Removes `path`/`key`.
    pub fn remove(path: &[&str], key: &str) -> Self {
        Self {
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            key: key.to_owned(),
            op: EditOp::Remove,
        }
    }

    fn path_refs(&self) -> Vec<&str> {
        self.path.iter().map(String::as_str).collect()
    }
}

/// A Settings change (§6.2): one key, plus keys changed with it in the same
/// write (the legacy `[render] graphics` removed when `protocol` is
/// written; in `keymap.toml` an old spelling of the entry removed, or the
/// other side of a key conflict unbound, J2), and the key's raw value as
/// the UI last saw it (`None`: absent), so a change made outside hexe
/// meanwhile is never overwritten.
#[derive(Clone, PartialEq)]
pub struct SettingsEdit {
    /// The file.
    pub file: ConfigFile,
    /// The change.
    pub edit: KeyEdit,
    /// Keys changed with it, applied in order after it (aliases removed,
    /// a conflicting binding unbound). The dry run judges the result of
    /// all of them together.
    pub also: Vec<KeyEdit>,
    /// The key's raw text when the UI last saw it; `None` = absent. Checked
    /// unless [`Self::force`].
    pub expect: Option<String>,
    /// More keys whose raw text must still be what the UI saw, checked like
    /// [`Self::expect`] (`(path, key, raw)`): the keymap editor's other
    /// entries in [`Self::also`], so a binding unbound on a stale view
    /// never overwrites a change made outside hexe (QA-262).
    pub also_expect: Vec<(Vec<String>, String, Option<String>)>,
    /// Skip the `expect` check (Render's "Save as default", which edits
    /// whatever is there).
    pub force: bool,
}

impl fmt::Debug for SettingsEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `expect` may be a secret's old value.
        f.debug_struct("SettingsEdit")
            .field("file", &self.file)
            .field("edit", &self.edit)
            .field("also", &self.also)
            .field("expect", &self.expect.as_ref().map(|_| "<raw>"))
            .field("also_expect", &self.also_expect.len())
            .field("force", &self.force)
            .finish()
    }
}

impl SettingsEdit {
    /// A checked edit of `edit` expecting `expect`.
    pub fn new(edit: KeyEdit, expect: Option<String>) -> Self {
        Self {
            file: ConfigFile::Config,
            edit,
            also: Vec::new(),
            expect,
            also_expect: Vec::new(),
            force: false,
        }
    }

    /// Identifies the key for queue collapsing.
    pub fn slot(&self) -> (ConfigFile, Vec<String>, String) {
        (self.file, self.edit.path.clone(), self.edit.key.clone())
    }
}

/// A successful write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// 1-based line of the key in the new file (`None` after a remove).
    pub line: Option<usize>,
    /// The file did not exist and was created.
    pub created: bool,
}

/// Why a write did not happen.
#[derive(Clone, PartialEq)]
pub enum SaveError {
    /// The key changed in the file since the UI saw it; `now` is its raw
    /// value there (`None`: absent).
    Conflict {
        /// The key's raw value in the file now.
        now: Option<String>,
    },
    /// The candidate file does not load, or adds a warning: the loader's
    /// error (or the new warning, as a `Parse` error without a location).
    Invalid(ConfigError),
    /// The current file does not parse; it is never rewritten.
    Unparseable(String),
    /// Reading or writing failed (`permission denied`).
    Io(String),
    /// A newer edit of the same key replaced this one before it ran.
    Superseded,
}

impl fmt::Debug for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `now` may be a secret.
            SaveError::Conflict { now } => f
                .debug_struct("Conflict")
                .field("now", &now.as_ref().map(|_| "<raw>"))
                .finish(),
            SaveError::Invalid(e) => f.debug_tuple("Invalid").field(e).finish(),
            SaveError::Unparseable(m) => f.debug_tuple("Unparseable").field(m).finish(),
            SaveError::Io(m) => f.debug_tuple("Io").field(m).finish(),
            SaveError::Superseded => f.write_str("Superseded"),
        }
    }
}

impl SaveError {
    /// One line for a toast or the row (`permission denied`).
    pub fn reason(&self) -> String {
        match self {
            SaveError::Conflict { .. } => "config.toml changed meanwhile".to_owned(),
            SaveError::Invalid(e) => match e {
                ConfigError::Parse { message, .. } => message.clone(),
                other => other.to_string(),
            },
            SaveError::Unparseable(m) | SaveError::Io(m) => m.clone(),
            SaveError::Superseded => "replaced by a newer change".to_owned(),
        }
    }

    /// True if every later write will fail the same way (a read-only
    /// directory or file): the pane title says so.
    pub fn is_read_only(&self) -> bool {
        matches!(self, SaveError::Io(m) if m.contains("ermission denied")
            || m.contains("ead-only file system")
            || m == READ_ONLY_FILE
            || m == READ_ONLY_KEYMAP)
    }
}

/// Why an edit could not be applied to a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    /// The text does not parse as TOML.
    Unparseable(String),
    /// A table on the path holds something else (`render = 3`).
    NotATable(String),
    /// The edited text would not hold exactly the intended change (why);
    /// nothing is written.
    Unverified(String),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::Unparseable(m) => write!(f, "does not parse ({m}); fix it first"),
            ApplyError::NotATable(p) => write!(f, "`{p}` is not a table"),
            ApplyError::Unverified(why) => write!(f, "not saved: {why}"),
        }
    }
}

/// Where a key sits in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySpan {
    /// The value's bytes.
    pub value: Range<usize>,
    /// The key's bytes (the leaf key, without dotted parents).
    pub key: Range<usize>,
    /// 1-based line of the value.
    pub line: usize,
}

/// Parses `text` for spans.
fn parse(text: &str) -> Result<toml_edit::ImDocument<&str>, ApplyError> {
    toml_edit::ImDocument::parse(text)
        .map_err(|e| ApplyError::Unparseable(super::one_line(e.message())))
}

/// The table-like at `path` (tables, inline tables, dotted tables).
fn table_at<'a>(
    root: &'a toml_edit::Table,
    path: &[&str],
) -> Result<Option<&'a dyn toml_edit::TableLike>, ApplyError> {
    let mut at: &dyn toml_edit::TableLike = root;
    for (i, name) in path.iter().enumerate() {
        match at.get(name) {
            None => return Ok(None),
            Some(item) => match item.as_table_like() {
                Some(t) => at = t,
                None => {
                    return Err(ApplyError::NotATable(
                        path.get(..=i).unwrap_or_default().join("."),
                    ))
                }
            },
        }
    }
    Ok(Some(at))
}

/// Where `path`/`key` is in `text`, if it is there as a value.
///
/// A key of a renamed table ([`super::LEGACY_SECTIONS`], `[oracle]`) is
/// found in the old table (`[collaborator]`) when only that one is in the
/// file, as the loader reads it.
pub fn locate(text: &str, path: &[&str], key: &str) -> Result<Option<KeySpan>, ApplyError> {
    let doc = parse(text)?;
    if let Some(old) = legacy_table(&doc, path) {
        let mut aliased = path.to_vec();
        if let Some(first) = aliased.first_mut() {
            *first = old;
        }
        return Ok(locate_in(&doc, text, &aliased, key));
    }
    Ok(locate_in(&doc, text, path, key))
}

/// The old name of `path`'s first table when `doc` holds only the old one
/// ([`super::LEGACY_SECTIONS`]): `Some("collaborator")` for `["oracle"]` in
/// a file with `[collaborator]` and no `[oracle]`.
fn legacy_table(doc: &toml_edit::ImDocument<&str>, path: &[&str]) -> Option<&'static str> {
    let first = *path.first()?;
    let (old, _) = super::LEGACY_SECTIONS
        .iter()
        .find(|(_, new)| *new == first)?;
    let root = doc.as_table();
    (!root.contains_key(first) && root.contains_key(old)).then_some(*old)
}

/// `text` with the old table `edit` stands for renamed to its current name
/// (only the name's bytes change: `[collaborator]` → `[oracle]`, keys and
/// comments kept), so a Settings edit of an `[oracle]` key in a file that
/// still says `[collaborator]` updates that table instead of adding an
/// `[oracle]` that would shadow it. `text` itself when there is nothing to
/// rename, or when a remove would not change anything anyway. Refused when
/// the rename cannot be done in one place (dotted `collaborator.x = …` keys
/// on several lines): the user renames it by hand.
fn migrate_legacy_table(text: &str, edit: &KeyEdit) -> Result<String, ApplyError> {
    let doc = parse(text)?;
    let path = edit.path_refs();
    let Some(old) = legacy_table(&doc, &path) else {
        return Ok(text.to_owned());
    };
    let new = path.first().copied().unwrap_or_default();
    if edit.op == EditOp::Remove && locate(text, &path, &edit.key)?.is_none() {
        return Ok(text.to_owned());
    }
    let refuse = || {
        ApplyError::Unverified(format!(
            "`[{old}]` was renamed `[{new}]`; rename the table in config.toml first"
        ))
    };
    let span = doc
        .as_table()
        .get_key_value(old)
        .and_then(|(k, _)| k.span())
        .ok_or_else(refuse)?;
    let mut out = String::with_capacity(text.len());
    out.push_str(text.get(..span.start).ok_or_else(refuse)?);
    out.push_str(&toml_edit::Key::new(new).to_string());
    out.push_str(text.get(span.end..).ok_or_else(refuse)?);
    // Exactly the table moved, nothing else (a second dotted line would
    // still say `collaborator`).
    let (Ok(mut want), Ok(got)) = (text.parse::<toml::Table>(), out.parse::<toml::Table>()) else {
        return Err(refuse());
    };
    let moved = want.remove(old).ok_or_else(refuse)?;
    want.insert(new.to_owned(), moved);
    if same_table(&want, &got) {
        Ok(out)
    } else {
        Err(refuse())
    }
}

fn locate_in(
    doc: &toml_edit::ImDocument<&str>,
    text: &str,
    path: &[&str],
    key: &str,
) -> Option<KeySpan> {
    let table = table_at(doc.as_table(), path).ok().flatten()?;
    let (k, item) = table.get_key_value(key)?;
    let value = item.span()?;
    let key_span = k.span().unwrap_or(value.start..value.start);
    Some(KeySpan {
        line: super::Location::of(text, value.start).line,
        value,
        key: key_span,
    })
}

/// The raw text of `path`/`key` in `text` (`"dark"`, `3`), the value the
/// conflict check compares; `None` if absent or the text does not parse.
pub fn raw_value(text: &str, path: &[&str], key: &str) -> Option<String> {
    let span = locate(text, path, key).ok()??;
    text.get(span.value).map(str::to_owned)
}

/// How to put `path`/`key`'s own line back if it is removed (QA-208), read
/// from `text` while the key is still there. `None` when the key is absent,
/// does not own its line (shares it with others), or the text does not
/// parse — the undo then falls back to a plain value set.
pub fn restore_of(text: &str, path: &[&str], key: &str) -> Option<RestoreLine> {
    let doc = parse(text).ok()?;
    let span = locate_in(&doc, text, path, key)?;
    // The same "owns its line" rule the removal uses (only then is removing
    // a whole-line splice we can undo verbatim).
    let start = line_start(text, span.key.start);
    let lead = text.get(start..span.key.start).unwrap_or_default();
    let owns = lead
        .chars()
        .all(|c| c.is_whitespace() || c.is_alphanumeric() || "_-.\"'".contains(c))
        && rest_is_comment(text, span.value.end);
    if !owns {
        return None;
    }
    let end = line_end(text, span.value.end);
    let line = text
        .get(start..end)
        .unwrap_or_default()
        .trim_end_matches(['\n', '\r'])
        .to_owned();
    let value = text.get(span.value).map(str::to_owned)?;
    // The neighbour keys by file order (span start), robust to toml_edit's
    // own ordering.
    let table = table_at(doc.as_table(), path).ok().flatten()?;
    let mut sibs: Vec<(usize, &str)> = table
        .iter()
        .filter_map(|(name, _)| Some((table.get_key_value(name)?.0.span()?.start, name)))
        .collect();
    sibs.sort_by_key(|(at, _)| *at);
    let idx = sibs.iter().position(|(_, n)| *n == key)?;
    let after = idx
        .checked_sub(1)
        .and_then(|i| sibs.get(i))
        .map(|(_, n)| (*n).to_owned());
    let before = sibs.get(idx + 1).map(|(_, n)| (*n).to_owned());
    Some(RestoreLine {
        value,
        line,
        after,
        before,
    })
}

/// Start of the line holding byte `at`.
fn line_start(text: &str, at: usize) -> usize {
    text.get(..at)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1)
}

/// End of the line holding byte `at`, after its newline (or the text end).
fn line_end(text: &str, at: usize) -> usize {
    text.get(at..)
        .and_then(|s| s.find('\n'))
        .map_or(text.len(), |i| at + i + 1)
}

/// True if the rest of the line after `at` is blank or a comment.
fn rest_is_comment(text: &str, at: usize) -> bool {
    let end = line_end(text, at);
    let rest = text.get(at..end).unwrap_or_default().trim();
    rest.is_empty() || rest.starts_with('#')
}

/// `text` with `edit` applied, changing only the bytes of the edited key.
///
/// The result is checked against the intended change: if it parses, it
/// must hold exactly what `text` held with only this key changed (a raw
/// value like `5, hover = false` cannot add a key to an inline table, a
/// new root key cannot land in the last table). A result that does not
/// parse is returned as is: callers dry-run the loader, whose message the
/// user sees.
pub fn apply(text: &str, edit: &KeyEdit) -> Result<String, ApplyError> {
    apply_opt(text, edit, false)
}

/// [`apply`], but a header the removal empties is dropped (QA-265). Used for
/// `keymap.toml`, where undoing the first bind in a `[context]` must leave
/// the file byte-identical; `config.toml` keeps an emptied `[section]`.
pub fn apply_keymap(text: &str, edit: &KeyEdit) -> Result<String, ApplyError> {
    apply_opt(text, edit, true)
}

fn apply_opt(text: &str, edit: &KeyEdit, drop_empty_header: bool) -> Result<String, ApplyError> {
    // A byte-order mark stays where it is: edited around, never dropped
    // (toml_edit's document and the first line's removal both lost it).
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return apply_opt(rest, edit, drop_empty_header).map(|out| format!("\u{feff}{out}"));
    }
    let text = migrate_legacy_table(text, edit)?;
    let out = apply_unchecked(&text, edit, drop_empty_header)?;
    verify(&text, &out, edit)?;
    Ok(out)
}

/// The line ending of `text` (`\r\n` if its first line has one).
fn eol(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes().get(i - 1) == Some(&b'\r') => "\r\n",
        _ => "\n",
    }
}

/// Drops a top-level standalone header that `path`'s key removal just
/// emptied, plus the one blank line the header was created with (QA-265).
/// The header is only removed when it holds nothing else and carries no
/// comment of its own; anything else is left untouched.
fn drop_emptied_header(out: String, path: &[&str]) -> String {
    let [name] = path else { return out };
    let Ok(doc) = parse(&out) else { return out };
    let span = match doc.as_table().get(name) {
        Some(toml_edit::Item::Table(t)) if !t.is_implicit() && !t.is_dotted() && t.is_empty() => {
            t.span()
        }
        _ => return out,
    };
    let Some(span) = span else { return out };
    let hstart = line_start(&out, span.start);
    let hend = line_end(&out, span.end);
    // The header must own its line, exactly `[name]` (no trailing comment).
    let bare = out.get(hstart..hend).unwrap_or_default().trim();
    if bare != format!("[{name}]") && bare != format!("[{}]", toml_edit::Key::new(*name)) {
        return out;
    }
    // Only a freshly-created header is dropped: it is either at the start of
    // the file or preceded by the blank line it was given. A header with a
    // comment or content right above it (so a user wrote it) is left alone.
    let before = out.get(..hstart).unwrap_or_default();
    let cut = if hstart == 0 {
        0
    } else if before.ends_with("\n\n") {
        hstart - 1
    } else {
        return out;
    };
    let mut res = String::with_capacity(out.len());
    res.push_str(out.get(..cut).unwrap_or_default());
    res.push_str(out.get(hend..).unwrap_or_default());
    res
}

/// Tables without keys removed, recursively (a removed last dotted key
/// takes its implied table with it; an emptied `[header]` stays).
fn prune(t: &mut toml::Table) {
    for (_, v) in t.iter_mut() {
        if let toml::Value::Table(sub) = v {
            prune(sub);
        }
    }
    let empty: Vec<String> = t
        .iter()
        .filter(|(_, v)| matches!(v, toml::Value::Table(sub) if sub.is_empty()))
        .map(|(k, _)| k.clone())
        .collect();
    for k in empty {
        t.remove(&k);
    }
}

/// Value equality with `nan == nan` (a float edit to NaN still verifies).
fn same(a: &toml::Value, b: &toml::Value) -> bool {
    use toml::Value as V;
    match (a, b) {
        (V::Float(x), V::Float(y)) => x == y || (x.is_nan() && y.is_nan()),
        (V::Array(x), V::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (V::Table(x), V::Table(y)) => same_table(x, y),
        _ => a == b,
    }
}

fn same_table(a: &toml::Table, b: &toml::Table) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
}

/// Checks that `after` (if it parses) is `before` with only `edit` made.
fn verify(before: &str, after: &str, edit: &KeyEdit) -> Result<(), ApplyError> {
    let refuse = |why: &str| Err(ApplyError::Unverified(why.to_owned()));
    let Ok(mut after) = after.parse::<toml::Table>() else {
        return Ok(());
    };
    let Ok(mut want) = before.parse::<toml::Table>() else {
        return refuse("the file does not parse");
    };
    let mut at = &mut want;
    for name in &edit.path {
        let entry = at
            .entry(name.clone())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        match entry {
            toml::Value::Table(t) => at = t,
            _ => return Err(ApplyError::NotATable(edit.path.join("."))),
        }
    }
    let set_value = |at: &mut toml::Table, repr: String| -> Result<(), ApplyError> {
        let Ok(mut one) = format!("v = {repr}").parse::<toml::Table>() else {
            return refuse("the value is not one TOML value");
        };
        let Some(value) = one.remove("v").filter(|_| one.is_empty()) else {
            return refuse("the value is not one TOML value");
        };
        at.insert(edit.key.clone(), value);
        Ok(())
    };
    match &edit.op {
        EditOp::Remove => {
            at.remove(&edit.key);
        }
        EditOp::Set(v) => set_value(at, v.repr())?,
        EditOp::Restore(r) => set_value(at, EditValue::Raw(r.value.clone()).repr())?,
    }
    prune(&mut want);
    prune(&mut after);
    if same_table(&want, &after) {
        Ok(())
    } else {
        refuse("the edit would change other keys")
    }
}

fn apply_unchecked(
    text: &str,
    edit: &KeyEdit,
    drop_empty_header: bool,
) -> Result<String, ApplyError> {
    let doc = parse(text)?;
    let path = edit.path_refs();
    let table = table_at(doc.as_table(), &path)?;
    let found = locate_in(&doc, text, &path, &edit.key);
    match (&edit.op, found) {
        (EditOp::Set(v), Some(span)) => {
            let mut out = String::with_capacity(text.len() + 16);
            out.push_str(text.get(..span.value.start).unwrap_or_default());
            out.push_str(&v.repr());
            out.push_str(text.get(span.value.end..).unwrap_or_default());
            Ok(out)
        }
        (EditOp::Remove, None) => Ok(text.to_owned()),
        (EditOp::Remove, Some(span)) => {
            let start = line_start(text, span.key.start);
            let lead = text.get(start..span.key.start).unwrap_or_default();
            // The key owns its line when only its (dotted) path is before it
            // and only a comment after it.
            let own_line = lead
                .chars()
                .all(|c| c.is_whitespace() || c.is_alphanumeric() || "_-.\"'".contains(c))
                && rest_is_comment(text, span.value.end);
            if own_line {
                let end = line_end(text, span.value.end);
                let mut out = String::with_capacity(text.len());
                out.push_str(text.get(..start).unwrap_or_default());
                out.push_str(text.get(end..).unwrap_or_default());
                // QA-265: undoing the first bind in a table (keymap editor
                // `[global]`) must leave the file byte-identical. Removing
                // the last key of a standalone header that was created for
                // it drops the now-empty header line (and the blank line it
                // was given) too. Only for `keymap.toml`; `config.toml`
                // keeps an emptied `[section]`.
                Ok(if drop_empty_header {
                    drop_emptied_header(out, &path)
                } else {
                    out
                })
            } else {
                apply_mut(text, edit)
            }
        }
        (EditOp::Set(v), None) => {
            let nl = eol(text);
            let line = format!("{} = {}", toml_edit::Key::new(edit.key.as_str()), v.repr());
            if path.is_empty() {
                // A root key goes before the first `[header]`: at the end of
                // the file it would land in the last table.
                let first = first_header(doc.as_table()).map(|s| line_start(text, s));
                let at = first.unwrap_or(text.len());
                let before = text.get(..at).unwrap_or_default();
                let mut out = String::with_capacity(text.len() + line.len() + 2);
                out.push_str(before);
                if !before.is_empty() && !before.ends_with('\n') {
                    out.push_str(nl);
                }
                out.push_str(&line);
                out.push_str(nl);
                out.push_str(text.get(at..).unwrap_or_default());
                return Ok(out);
            }
            let standard = table
                .and_then(|_| doc_table(&doc, &path))
                .filter(|t| !t.is_implicit() && !t.is_dotted());
            match (table, standard) {
                // A `[table]` the user wrote: after its last key.
                (Some(_), Some(t)) => {
                    let end = t.span().map_or(text.len(), |s| line_end(text, s.end));
                    let mut out = String::with_capacity(text.len() + line.len() + 2);
                    let before = text.get(..end).unwrap_or_default();
                    out.push_str(before);
                    if !before.is_empty() && !before.ends_with('\n') {
                        out.push_str(nl);
                    }
                    out.push_str(&line);
                    out.push_str(nl);
                    out.push_str(text.get(end..).unwrap_or_default());
                    Ok(out)
                }
                // Missing, or only implied by sub-tables: a header at the end.
                (None, _) | (Some(_), None) if !inline_parent(&doc, &path) => {
                    let mut out = text.to_owned();
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push_str(nl);
                    }
                    if !out.trim().is_empty() {
                        out.push_str(nl);
                    }
                    if !path.is_empty() {
                        let header: Vec<String> = path
                            .iter()
                            .map(|p| toml_edit::Key::new(*p).to_string())
                            .collect();
                        out.push_str(&format!("[{}]{nl}", header.join(".")));
                    }
                    out.push_str(&line);
                    out.push_str(nl);
                    Ok(out)
                }
                // An inline table or dotted keys: edited where they are.
                _ => apply_mut(text, edit),
            }
        }
        // Restoring a value that is somehow already there: just set it.
        (EditOp::Restore(r), Some(span)) => {
            let mut out = String::with_capacity(text.len() + 16);
            out.push_str(text.get(..span.value.start).unwrap_or_default());
            out.push_str(&EditValue::Raw(r.value.clone()).repr());
            out.push_str(text.get(span.value.end..).unwrap_or_default());
            Ok(out)
        }
        // Undo of a removal: put the line back among its old neighbours; if
        // they are gone, fall back to a plain value set at the table's end.
        (EditOp::Restore(r), None) => {
            if let Some(out) = place_restored(&doc, text, &path, r) {
                return Ok(out);
            }
            let set = KeyEdit {
                path: edit.path.clone(),
                key: edit.key.clone(),
                op: EditOp::Set(EditValue::Raw(r.value.clone())),
            };
            apply_unchecked(text, &set, drop_empty_header)
        }
    }
}

/// Splices `r.line` back into `text` at its old place: right before the key
/// that followed it, else right after the one that preceded it, else just
/// under the table header. `None` when none of those anchors can be found.
fn place_restored(
    doc: &toml_edit::ImDocument<&str>,
    text: &str,
    path: &[&str],
    r: &RestoreLine,
) -> Option<String> {
    let nl = eol(text);
    let pos = r
        .before
        .as_ref()
        .and_then(|k| locate_in(doc, text, path, k))
        .map(|s| line_start(text, s.key.start))
        .or_else(|| {
            r.after
                .as_ref()
                .and_then(|k| locate_in(doc, text, path, k))
                .map(|s| line_end(text, s.value.end))
        })
        .or_else(|| {
            doc_table(doc, path)
                .and_then(|t| t.span())
                .map(|s| line_end(text, s.start))
        })?;
    let mut out = String::with_capacity(text.len() + r.line.len() + nl.len());
    out.push_str(text.get(..pos).unwrap_or_default());
    out.push_str(&r.line);
    out.push_str(nl);
    out.push_str(text.get(pos..).unwrap_or_default());
    Some(out)
}

/// Start of the first `[table]` / `[[array]]` header under `t`, at any
/// depth (`[render.pdf]` with an implied `render`).
fn first_header(t: &toml_edit::Table) -> Option<usize> {
    t.iter()
        .filter_map(|(_, item)| match item {
            toml_edit::Item::Table(sub) => {
                let own = (!sub.is_implicit() && !sub.is_dotted())
                    .then(|| sub.span().map(|s| s.start))
                    .flatten();
                own.into_iter().chain(first_header(sub)).min()
            }
            toml_edit::Item::ArrayOfTables(a) => {
                a.iter().filter_map(|t| t.span()).map(|s| s.start).min()
            }
            _ => None,
        })
        .min()
}

/// The standard table at `path`, if the path is all standard tables.
fn doc_table<'a>(
    doc: &'a toml_edit::ImDocument<&str>,
    path: &[&str],
) -> Option<&'a toml_edit::Table> {
    let mut at = doc.as_table();
    for p in path {
        at = at.get(p)?.as_table()?;
    }
    Some(at)
}

/// True if some table on `path` is an inline table or dotted (new keys
/// must go inside it, not under a new header).
fn inline_parent(doc: &toml_edit::ImDocument<&str>, path: &[&str]) -> bool {
    let mut at = doc.as_table();
    for p in path {
        match at.get(p) {
            None => return false,
            Some(item) => match item.as_table() {
                Some(t) if t.is_dotted() => return true,
                Some(t) => at = t,
                None => return item.as_table_like().is_some(),
            },
        }
    }
    false
}

/// The fallback for keys inside inline tables or dotted tables:
/// `toml_edit`'s mutable document, keeping the replaced value's decor.
fn apply_mut(text: &str, edit: &KeyEdit) -> Result<String, ApplyError> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| ApplyError::Unparseable(super::one_line(e.message())))?;
    let mut at: &mut dyn toml_edit::TableLike = doc.as_table_mut();
    for (i, name) in edit.path.iter().enumerate() {
        if !at.contains_key(name) {
            if edit.op == EditOp::Remove {
                return Ok(text.to_owned());
            }
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            at.insert(name, toml_edit::Item::Table(t));
        }
        at = at
            .get_mut(name)
            .and_then(toml_edit::Item::as_table_like_mut)
            .ok_or_else(|| {
                ApplyError::NotATable(edit.path.get(..=i).unwrap_or_default().join("."))
            })?;
    }
    // A Restore in an inline/dotted table has no spot to keep, so it is a
    // plain value set (its line and neighbours only matter for `[table]`s).
    let restored;
    let effective = match &edit.op {
        EditOp::Restore(r) => {
            restored = EditValue::Raw(r.value.clone());
            Some(&restored)
        }
        EditOp::Set(v) => Some(v),
        EditOp::Remove => None,
    };
    match effective {
        None => {
            at.remove(&edit.key);
        }
        Some(v) => {
            let mut value: toml_edit::Value = match v {
                EditValue::Bool(b) => (*b).into(),
                EditValue::Int(i) => (*i).into(),
                EditValue::Float(x) => (*x).into(),
                // Our escaping (bidi, invisible), not toml_edit's.
                EditValue::Str(_) | EditValue::Raw(_) | EditValue::Lines(_) => {
                    v.repr().parse().map_err(|e: toml_edit::TomlError| {
                        ApplyError::Unparseable(super::one_line(e.message()))
                    })?
                }
            };
            // Keep the old value's decor (its trailing comment).
            if let Some(old) = at.get(&edit.key).and_then(toml_edit::Item::as_value) {
                *value.decor_mut() = old.decor().clone();
            } else {
                value.decor_mut().set_prefix(" ");
            }
            at.insert(&edit.key, toml_edit::Item::Value(value));
        }
    }
    Ok(doc.to_string())
}

/// The config file to edit in `dir`, following a symlink to its target.
fn resolve(path: &Path) -> Result<PathBuf, SaveError> {
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = match std::fs::canonicalize(path) {
        Ok(p) => p,
        // A dangling link: renaming onto `path` would replace the link
        // with a regular file (QA R2); leave it to the user.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && is_link => {
            return Err(SaveError::Io(format!(
                "{} is a link to a missing file; not changed",
                path.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => {
            return Err(SaveError::Io(format!(
                "cannot read {}: {e}",
                path.display()
            )))
        }
    };
    if std::fs::metadata(&target).is_ok_and(|m| !m.is_file()) {
        return Err(SaveError::Io(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    Ok(target)
}

/// The text of `path` (`None`: absent), capped and UTF-8 only.
fn read(path: &Path) -> Result<Option<String>, SaveError> {
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SaveError::Io(io_reason(&e))),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| SaveError::Io(io_reason(&e)))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
        return Err(SaveError::Unparseable("too large to edit".to_owned()));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| SaveError::Unparseable("not UTF-8".to_owned()))
}

/// A short OS reason (`permission denied`, `disk full`).
fn io_reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        std::io::ErrorKind::StorageFull => "disk full".to_owned(),
        std::io::ErrorKind::ReadOnlyFilesystem => "read-only file system".to_owned(),
        _ => {
            let s = e.to_string();
            // `Permission denied (os error 13)` → `permission denied`.
            let s = s.split(" (os error").next().unwrap_or(&s).to_owned();
            let mut c = s.chars();
            match c.next() {
                Some(f) => f.to_lowercase().chain(c).collect(),
                None => s,
            }
        }
    }
}

/// Runs the loader on `sources` with `file` replaced by `text`.
fn dry_run(
    dir: &Path,
    sources: &Sources,
    file: ConfigFile,
    text: Option<String>,
) -> Result<super::Config, ConfigError> {
    let mut candidate = sources.clone();
    match file {
        ConfigFile::Config => candidate.config = text,
        ConfigFile::Keymap => candidate.keymap = text,
    }
    from_sources(dir, &candidate)
}

/// The text of `file` in `sources`.
fn text_of(sources: &Sources, file: ConfigFile) -> Option<String> {
    match file {
        ConfigFile::Config => sources.config.clone(),
        ConfigFile::Keymap => sources.keymap.clone(),
    }
}

/// The §5.1 rule over already-read texts: `candidate` replaces `file` and
/// must load, with no warning the current text does not have (a current
/// text that does not load allows any candidate that does). A notice
/// ([`super::ConfigWarning::is_notice`]) never refuses (QA-3068). Pure, so the UI
/// runs it while the user types and the worker runs it on the file as it
/// is. For `keymap.toml` (J2) a new conflict is a new loader warning, so
/// it is refused the same way.
pub fn check_candidate_file(
    dir: &Path,
    sources: &Sources,
    file: ConfigFile,
    candidate: &str,
) -> Result<(), ConfigError> {
    let now = dry_run(dir, sources, file, text_of(sources, file));
    let next = dry_run(dir, sources, file, Some(candidate.to_owned()))?;
    if let Ok(now) = now {
        if let Some(w) = next
            .warnings
            .iter()
            .find(|w| !w.is_notice() && !now.warnings.contains(w))
        {
            return Err(ConfigError::Parse {
                path: w.file.clone(),
                location: None,
                message: w.message.clone(),
            });
        }
    }
    Ok(())
}

/// The whole pipeline for one edit in config directory `dir` (blocking).
pub fn write(dir: &Path, edit: &SettingsEdit) -> Result<Saved, SaveError> {
    let path = dir.join(edit.file.name());
    let target = resolve(&path)?;
    let current = read(&target)?;
    let text = current.clone().unwrap_or_default();
    let key_path = edit.edit.path_refs();
    if !edit.force {
        let now = match locate(&text, &key_path, &edit.edit.key) {
            Ok(span) => span.and_then(|s| text.get(s.value).map(str::to_owned)),
            Err(e) => return Err(SaveError::Unparseable(e.to_string())),
        };
        if now != edit.expect {
            return Err(SaveError::Conflict { now });
        }
        for (path, key, want) in &edit.also_expect {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let there = match locate(&text, &path, key) {
                Ok(span) => span.and_then(|s| text.get(s.value).map(str::to_owned)),
                Err(e) => return Err(SaveError::Unparseable(e.to_string())),
            };
            if &there != want {
                return Err(SaveError::Conflict { now });
            }
        }
    }
    let refused = |e: ApplyError| match e {
        ApplyError::Unparseable(_) => SaveError::Unparseable(e.to_string()),
        ApplyError::NotATable(_) | ApplyError::Unverified(_) => {
            SaveError::Invalid(ConfigError::Parse {
                path: path.clone(),
                location: None,
                message: e.to_string(),
            })
        }
    };
    let apply_fn = if edit.file == ConfigFile::Keymap {
        apply_keymap
    } else {
        apply
    };
    let mut next = apply_fn(&text, &edit.edit).map_err(refused)?;
    for also in &edit.also {
        next = apply_fn(&next, also).map_err(refused)?;
    }
    if next == text {
        // Nothing to change (a reset of an absent key): no write, and no
        // file created for it.
        return Ok(Saved {
            line: line_of(&next, edit),
            created: false,
        });
    }
    let created = current.is_none();
    if created || text.trim().is_empty() {
        next = format!("{}{}", edit.file.header(), next.trim_start_matches('\n'));
    }
    if Some(&next) == current.as_ref() {
        return Ok(Saved {
            line: line_of(&next, edit),
            created: false,
        });
    }
    // The other files as they are now, for the dry run.
    let mut others = Sources {
        config: read(&dir.join(CONFIG_FILE)).ok().flatten(),
        keymap: read(&dir.join(super::KEYMAP_FILE)).ok().flatten(),
        theme: read(&dir.join(super::THEME_FILE)).ok().flatten(),
    };
    match edit.file {
        ConfigFile::Config => others.config = current,
        ConfigFile::Keymap => others.keymap = current,
    }
    check_candidate_file(dir, &others, edit.file, &next).map_err(SaveError::Invalid)?;
    replace(&path, &target, &next, created, edit.file)?;
    Ok(Saved {
        line: line_of(&next, edit),
        created,
    })
}

fn line_of(text: &str, edit: &SettingsEdit) -> Option<usize> {
    let span = locate(text, &edit.edit.path_refs(), &edit.edit.key).ok()??;
    Some(span.line)
}

/// Why a write to a file without write permission is refused (QA-172).
pub const READ_ONLY_FILE: &str = "config.toml is read-only";
/// [`READ_ONLY_FILE`] for `keymap.toml`.
pub const READ_ONLY_KEYMAP: &str = "keymap.toml is read-only";

/// Replaces `target` (the resolved `path`) with `text` atomically.
///
/// A target without any write permission (`chmod 444`, also behind a
/// symlink) is refused: the rename would replace it anyway, since only
/// the directory's permissions matter to it, and `chmod -w` is how a user
/// locks a config (QA-172).
fn replace(
    path: &Path,
    target: &Path,
    text: &str,
    created: bool,
    file: ConfigFile,
) -> Result<(), SaveError> {
    // A file the loader would refuse is not written (CRASHFILES-7).
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
        return Err(SaveError::Io(format!(
            "the file would be over {} KiB",
            MAX_FILE_BYTES / 1024
        )));
    }
    if std::fs::metadata(target).is_ok_and(|m| m.permissions().readonly()) {
        return Err(SaveError::Io(file.read_only_reason().to_owned()));
    }
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| SaveError::Io(io_reason(&e)))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| SaveError::Io(io_reason(&e)))?;
    // Keep the old file's permissions (a private config stays private); a
    // new one is the owner's only (it may hold an Oracle token).
    if let Ok(meta) = std::fs::metadata(target) {
        let _ = std::fs::set_permissions(tmp.path(), meta.permissions());
    } else if created {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(test)]
    if tests::FAIL_WRITE.with(std::cell::Cell::get) {
        // A full disk, after the temp file exists (it must not stay).
        return Err(SaveError::Io(io_reason(&std::io::Error::from(
            std::io::ErrorKind::StorageFull,
        ))));
    }
    tmp.write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| SaveError::Io(io_reason(&e)))?;
    tmp.persist(target).map_err(|e| {
        tracing::warn!(path = %path.display(), error = %e.error, "config write failed");
        SaveError::Io(io_reason(&e.error))
    })?;
    Ok(())
}

/// Refuses a background write into a `config.toml` that does not load
/// as it is (playtest #6, QA-2320): HEXE then runs on its defaults and
/// leaves the file exactly as the user left it. A Settings edit
/// ([`write`]) has its own rule: only an edit after which the file loads.
fn refuse_broken(path: &Path, current: Option<&str>) -> Result<(), String> {
    let Some(text) = current else {
        return Ok(());
    };
    let dir = path.parent().unwrap_or(Path::new(""));
    let sources = Sources {
        config: Some(text.to_owned()),
        ..Sources::default()
    };
    match super::from_sources(dir, &sources) {
        Ok(_) => Ok(()),
        Err(e) => Err(format!(
            "{} does not load ({}); nothing written until it is fixed",
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned()
            ),
            e.reason()
        )),
    }
}

/// Sets string values without the conflict check (Render's "Save … as
/// default", R2/R3), through the same edit code as Settings, so its writes
/// keep comments too. Blocking. `Err` is one line for a toast.
pub fn write_values(path: &Path, edits: &[(&[&str], &str, &str)]) -> Result<(), String> {
    let target = resolve(path).map_err(|e| e.reason())?;
    let current = read(&target).map_err(|e| match e {
        SaveError::Unparseable(m) => format!("{} is {m}", path.display()),
        other => format!("cannot read {}: {}", path.display(), other.reason()),
    })?;
    let mut text = current.clone().unwrap_or_default();
    for (tables, key, value) in edits {
        let edit = KeyEdit::set(tables, key, EditValue::Str((*value).to_owned()));
        text = apply(&text, &edit).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    refuse_broken(path, current.as_deref())?;
    // No dry run here (force): at least never write a file that does not
    // parse.
    if let Err(e) = text.parse::<toml::Table>() {
        return Err(format!(
            "{}: not saved: {}",
            path.display(),
            super::one_line(e.message())
        ));
    }
    if Some(&text) == current.as_ref() {
        return Ok(());
    }
    replace(path, &target, &text, current.is_none(), ConfigFile::Config).map_err(|e| e.reason())
}

/// Writes `[layout.<tool_id>]` `orientation` / `ratio` in the config file at
/// `path` (created if missing), keeping comments and every other key, through
/// the same edit code as Settings. Only the keys given (`Some`) are written.
/// Blocking: call off the UI thread. `Err` is one line for a toast. The
/// pre-PL2 one-table form, kept for the tests of the old shape.
#[cfg(test)]
pub fn write_layout(
    path: &Path,
    tool_id: &str,
    orientation: Option<&str>,
    ratio: Option<&[u16]>,
) -> Result<(), String> {
    let mut edit = LayoutEdit::new(&["layout", tool_id]);
    if let Some(o) = orientation {
        edit.set
            .push(("orientation".into(), EditValue::Str(o.to_owned())));
    }
    if let Some(r) = ratio {
        edit.set.push(("ratio".into(), ratio_value(r)));
    }
    write_layout_edits(path, &[edit])
}

/// One table's change in a layout write (PL2): keys set, keys removed. A
/// table left with no key and no sub-table is removed, so a reset leaves no
/// stale `[layout.*]` header behind (`panels.md` section 8).
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEdit {
    /// The table path (`["layout", "scanner", "main"]`).
    pub table: Vec<String>,
    /// Keys to set.
    pub set: Vec<(String, EditValue)>,
    /// Keys to remove.
    pub remove: Vec<String>,
}

impl LayoutEdit {
    /// No change yet to the table at `path`.
    pub fn new(path: &[&str]) -> Self {
        Self {
            table: path.iter().map(|p| (*p).to_owned()).collect(),
            set: Vec::new(),
            remove: Vec::new(),
        }
    }

    /// Sets `key` to `value`, or removes it for `None`.
    pub fn put(mut self, key: &str, value: Option<EditValue>) -> Self {
        match value {
            Some(v) => self.set.push((key.to_owned(), v)),
            None => self.remove.push(key.to_owned()),
        }
        self
    }
}

/// `[70, 30]` as a TOML value.
fn ratio_value(r: &[u16]) -> EditValue {
    EditValue::Raw(format!(
        "[{}]",
        r.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
    ))
}

/// What one view of a tool saves (PL2, `panels.md` 11.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewSave {
    /// A view laid out by a layout tree: its persisted form, or `None` when
    /// it is the default (the table is removed).
    Tree(Option<String>),
    /// A hand-rolled view's `orientation` / `ratio` (each `None`: removed).
    Pair(Option<String>, Option<Vec<u16>>),
}

/// The edits that save `save` for `tool`'s view `view`; `default_view` is
/// the tool's first view, whose hand-rolled pair stays in `[layout.<tool>]`
/// (so an older hexe still reads it) and whose old pair a tree supersedes.
pub fn view_edits(tool: &str, view: &str, default_view: bool, save: ViewSave) -> Vec<LayoutEdit> {
    let own = LayoutEdit::new(&["layout", tool, view]);
    let legacy = LayoutEdit::new(&["layout", tool]);
    match save {
        ViewSave::Tree(tree) => {
            let version = tree.as_ref().map(|_| EditValue::Int(1));
            let own = own
                .put("version", version)
                .put("tree", tree.map(EditValue::Str))
                .put("orientation", None)
                .put("ratio", None);
            if default_view {
                vec![legacy.put("orientation", None).put("ratio", None), own]
            } else {
                vec![own]
            }
        }
        ViewSave::Pair(orientation, ratio) => {
            let at = if default_view { legacy } else { own };
            vec![at
                .put("orientation", orientation.map(EditValue::Str))
                .put("ratio", ratio.as_deref().map(ratio_value))]
        }
    }
}

/// Applies `edits` to the config file at `path` (created if missing),
/// keeping comments and every other key; tables the edits empty are
/// removed. Blocking: call off the UI thread. `Err` is one line for a toast.
pub fn write_layout_edits(path: &Path, edits: &[LayoutEdit]) -> Result<(), String> {
    let target = resolve(path).map_err(|e| e.reason())?;
    let current = read(&target).map_err(|e| match e {
        SaveError::Unparseable(m) => format!("{} is {m}", path.display()),
        other => format!("cannot read {}: {}", path.display(), other.reason()),
    })?;
    let mut text = current.clone().unwrap_or_default();
    for edit in edits {
        let tables: Vec<&str> = edit.table.iter().map(String::as_str).collect();
        for (key, value) in &edit.set {
            let e = KeyEdit::set(&tables, key, value.clone());
            text = apply(&text, &e).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        for key in &edit.remove {
            let e = KeyEdit::remove(&tables, key);
            text = apply(&text, &e).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    text = drop_empty_tables(&text, edits).map_err(|e| format!("{}: {e}", path.display()))?;
    refuse_broken(path, current.as_deref())?;
    if let Err(e) = text.parse::<toml::Table>() {
        return Err(format!(
            "{}: not saved: {}",
            path.display(),
            super::one_line(e.message())
        ));
    }
    if Some(&text) == current.as_ref() {
        return Ok(());
    }
    replace(path, &target, &text, current.is_none(), ConfigFile::Config).map_err(|e| e.reason())
}

/// Removes the header line of every table an edit names (and its parents
/// up to `[layout]`) that holds nothing any more, so a reset leaves no stale
/// `[layout.*]` header. Only the header's own line goes: comments around it
/// and every other byte stay. A header written another way (quoted keys) is
/// left in place, empty. Text with no such table is returned as is.
fn drop_empty_tables(text: &str, edits: &[LayoutEdit]) -> Result<String, String> {
    let mut paths: Vec<Vec<String>> = Vec::new();
    for e in edits {
        for n in (1..=e.table.len()).rev() {
            if let Some(p) = e.table.get(..n).filter(|p| !paths.iter().any(|q| q == p)) {
                paths.push(p.to_vec());
            }
        }
    }
    // Deepest first, so a parent emptied by its child goes too.
    paths.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut out = text.to_owned();
    for path in paths {
        let doc: toml_edit::DocumentMut = out
            .parse()
            .map_err(|e: toml_edit::TomlError| super::one_line(e.message()))?;
        let mut at: Option<&dyn toml_edit::TableLike> = Some(doc.as_table());
        for name in &path {
            at = at
                .and_then(|t| t.get(name))
                .and_then(toml_edit::Item::as_table_like);
        }
        if !at.is_some_and(|t| t.is_empty()) {
            continue;
        }
        let header = format!("[{}]", path.join("."));
        let mut start = 0;
        let mut cut = None;
        for line in out.split_inclusive('\n') {
            let bare = line.split('#').next().unwrap_or_default();
            let squeezed: String = bare.chars().filter(|c| !c.is_whitespace()).collect();
            if squeezed == header {
                cut = Some(start..start + line.len());
                break;
            }
            start += line.len();
        }
        if let Some(range) = cut {
            out.replace_range(range, "");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod tests;
