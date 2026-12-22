//! The plugin manifest (PC6, `docs/arch/plugin-contributions.md` §6.7):
//! `<config>/plugins/<dir>/plugin.toml`, read **before any plugin code
//! runs**.
//!
//! ```toml
//! [plugin]
//! id          = "acme.oast"        # [a-z0-9_.-]{1,64}; not script.*, not hexe.*
//! name        = "Acme OAST"
//! version     = "0.3.0"
//! api         = "1.6"
//! description = "Oracle provider for Acme's interaction server"
//! runtime     = "rhai"
//! entry       = "main.rhai"
//! capabilities = ["oracle.provider", "net:oast.acme.example"]
//!
//! [settings]
//! title = "Acme OAST"
//! [[settings.field]]
//! key = "server"
//! label = "Server"
//! kind = "text"
//! default = "oast.acme.example"
//!
//! [[oracle]]
//! name = "acme"
//! title = "Acme OAST"
//! ```
//!
//! [`parse_manifest`] is pure, bounded and never panics: at most
//! [`MAX_MANIFEST_BYTES`], every unknown key refused (the
//! `deny_unknown_fields` rule, checked by hand so the reason can name the
//! key), every value checked. Each refusal is a [`ManifestError`] whose
//! text is the exact reason Extensions shows (`docs/ux/plugin-views.md`
//! §13.3); manifest text inside a reason is escaped and cut ([`quote`]).
//! A settings field uses the same vocabulary as a script's `settings()`
//! (`rhai_fields`): the TOML table is read by the same reader.

use super::capability::{Capability, CapabilityError, MAX_NET_HOSTS};
use super::settings::{SettingsSection, MAX_SETTINGS_TITLE};
use super::view::MAX_PLUGIN_ID;
use super::{ApiVersion, API_VERSION};

/// The manifest's file name.
pub const MANIFEST_FILE: &str = "plugin.toml";
/// Largest manifest, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// Most `[[oracle]]` entries.
pub const MAX_ORACLE_DECLS: usize = 8;
/// Longest manifest value quoted in a reason, in characters.
const QUOTE_CHARS: usize = 40;
/// Longest free-text value (name, version, description), in bytes. A
/// longer one is cut, never refused: the UI cleans and cuts it again.
const MAX_TEXT: usize = 1024;

/// The keys of the top level.
const TOP_KEYS: &[&str] = &["plugin", "settings", "oracle"];
/// The keys of `[plugin]`.
const PLUGIN_KEYS: &[&str] = &[
    "id",
    "name",
    "version",
    "api",
    "description",
    "runtime",
    "entry",
    "capabilities",
];
/// The keys `[plugin]` must have, in the order a missing one is named.
const REQUIRED: &[&str] = &["id", "name", "version", "api", "runtime", "entry"];
/// The keys of `[settings]`.
const SETTINGS_KEYS: &[&str] = &["title", "field"];
/// The keys of one `[[oracle]]`.
const ORACLE_KEYS: &[&str] = &["name", "title"];

/// How the plugin's code runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Runtime {
    /// A Rhai script (`entry` is a `.rhai` file).
    Rhai,
}

/// One `[[oracle]]` entry: an Oracle provider the plugin will register
/// (PC7 builds the surface; PC6 lists it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleDecl {
    /// `[a-z0-9_]{1,32}`.
    pub name: String,
    /// Shown in the Oracle picker.
    pub title: String,
}

/// A parsed, checked `plugin.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// The plugin id (`[a-z0-9_.-]{1,64}`, not `script.*`, not `hexe.*`).
    pub id: String,
    /// Display name (untrusted text).
    pub name: String,
    /// The plugin's own version (untrusted text).
    pub version: String,
    /// The plugin API it was written for (major 1, minor ≤ the host's).
    pub api: ApiVersion,
    /// One-line description (untrusted text, may be empty).
    pub description: String,
    /// How its code runs.
    pub runtime: Runtime,
    /// The entry file, relative to the plugin folder.
    pub entry: String,
    /// What it asks to be allowed, in manifest order, no repeats.
    pub capabilities: Vec<Capability>,
    /// Its settings section, when it declares one.
    pub settings: Option<SettingsSection>,
    /// The Oracle providers it declares.
    pub oracle: Vec<OracleDecl>,
}

impl Manifest {
    /// The surfaces the manifest declares, as Extensions lists them
    /// before the code runs (`settings`, `oracle`).
    pub fn declared_surfaces(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.oracle.is_empty() {
            out.push("oracle");
        }
        if self.settings.is_some() {
            out.push("settings");
        }
        out
    }

    /// The capabilities that need the user's answer (every requested one;
    /// one this build does not implement is listed but never granted).
    pub fn gated(&self) -> &[Capability] {
        &self.capabilities
    }
}

/// Why a plugin folder cannot be loaded. The text is the exact reason
/// Extensions shows (`docs/ux/plugin-views.md` §13.3); quoted manifest
/// text is already escaped and cut ([`quote`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ManifestError {
    /// A folder with scripts and no manifest.
    #[error("no plugin.toml")]
    NoManifest,
    /// Over [`MAX_MANIFEST_BYTES`].
    #[error("plugin.toml over 64 KiB")]
    TooLarge,
    /// Not UTF-8.
    #[error("plugin.toml is not UTF-8 text")]
    NotUtf8,
    /// TOML syntax: the 1-based line and the parser's message (escaped,
    /// one line).
    #[error("plugin.toml line {line}: {message}")]
    Syntax {
        /// 1-based line.
        line: usize,
        /// The parser's message, escaped and cut.
        message: String,
    },
    /// A key no manifest has (`deny_unknown_fields`).
    #[error("plugin.toml: unknown field \"{0}\"")]
    UnknownField(String),
    /// A required key is missing.
    #[error("plugin.toml: missing \"{0}\"")]
    Missing(String),
    /// A key holds the wrong type of value.
    #[error("plugin.toml: \"{0}\" is not {1}")]
    WrongType(String, &'static str),
    /// The id has a character outside `[a-z0-9_.-]` or the wrong length.
    #[error("id \"{0}\" not allowed (a-z 0-9 . _ - up to 64)")]
    BadId(String),
    /// The id starts `script.` or `hexe.`.
    #[error("id \"{0}\" is reserved (script.* and hexe.*)")]
    ReservedId(String),
    /// Another folder (earlier by name) has the same id.
    #[error("id \"{id}\" is also used by {folder}")]
    DuplicateId {
        /// The id, quoted.
        id: String,
        /// The other folder, quoted.
        folder: String,
    },
    /// The API is not `1.x`.
    #[error("api \"{0}\" is not 1.x")]
    ApiNotOne(String),
    /// The API minor is newer than this build's.
    #[error("api {0} needs a newer hexe")]
    ApiTooNew(String),
    /// An unknown runtime.
    #[error("runtime \"{0}\" is not supported")]
    Runtime(String),
    /// `runtime = "process"`, which PC8 builds.
    #[error("runtime \"process\" needs a newer hexe")]
    RuntimeProcess,
    /// A capability name outside the table.
    #[error("unknown capability \"{0}\"")]
    UnknownCapability(String),
    /// A `net:` host that is not one exact name.
    #[error("net:{0} not allowed (exact names, no wildcard)")]
    BadNetHost(String),
    /// More than [`MAX_NET_HOSTS`] hosts.
    #[error("more than 8 net hosts")]
    TooManyHosts,
    /// The entry file is not in the folder.
    #[error("entry \"{0}\" not found")]
    EntryMissing(String),
    /// The entry escapes the folder (`..`, absolute, a symlink).
    #[error("entry \"{0}\" is outside the folder")]
    EntryOutside(String),
    /// `plugin.toml` is a symlink (never followed, QA-2736).
    #[error("plugin.toml is outside the folder")]
    ManifestOutside,
    /// Over the file count cap.
    #[error("too many files (64)")]
    TooManyFiles,
    /// Over the folder count cap.
    #[error("too many folders (64)")]
    TooManyFolders,
    /// Over the byte cap.
    #[error("over 4 MiB")]
    TooBig,
    /// A file that cannot be read (the OS reason is not shown: it may
    /// name a path outside the plugin).
    #[error("file \"{0}\" cannot be read")]
    Unreadable(String),
    /// The `[settings]` table cannot be declared.
    #[error("plugin.toml: settings: {0}")]
    Settings(String),
    /// An `[[oracle]]` entry cannot be declared.
    #[error("plugin.toml: oracle: {0}")]
    Oracle(String),
}

/// `text` as a reason quotes it: hidden characters (control, bidi,
/// zero-width, the BOM) written `\u{…}`, then cut to 40 characters in the
/// middle with `…`. Never panics, never longer than 40 characters plus
/// the escapes' text.
pub fn quote(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in text.chars().take(MAX_TEXT) {
        if hidden(c) {
            out.push(format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c.to_string());
        }
    }
    if out.len() <= QUOTE_CHARS {
        return out.concat();
    }
    let head = (QUOTE_CHARS - 1) / 2;
    let tail = QUOTE_CHARS - 1 - head;
    let mut s: String = out.iter().take(head).map(String::as_str).collect();
    s.push('…');
    s.extend(out.iter().skip(out.len() - tail).map(String::as_str));
    s
}

/// True for a character that must never reach the screen as itself.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}'
                | '\u{061c}'
                | '\u{feff}'
                | '\u{00ad}'
        )
}

/// True for an id the manifest may use: the plugin id rule, and not a
/// name hexe keeps (`script.*` for bare scripts, `hexe.*` for its own).
pub fn check_id(id: &str) -> Result<(), ManifestError> {
    if !super::view::valid_plugin_id(id) || id.len() > MAX_PLUGIN_ID {
        return Err(ManifestError::BadId(quote(id)));
    }
    if id.starts_with("script.") || id.starts_with("hexe.") {
        return Err(ManifestError::ReservedId(quote(id)));
    }
    Ok(())
}

/// The first line of a TOML parser message, escaped and cut.
fn one_line(message: &str) -> String {
    let first = message.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    quote(first.trim())
}

/// The 1-based line of byte `at` in `text`.
fn line_of(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    text.as_bytes()
        .get(..at)
        .map_or(0, |b| b.iter().filter(|c| **c == b'\n').count())
        + 1
}

/// The first key of `table` not in `known`.
fn unknown(table: &toml::Table, known: &[&str]) -> Result<(), ManifestError> {
    match table.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(ManifestError::UnknownField(quote(k))),
        None => Ok(()),
    }
}

/// Text of `key` in `table` (required or not).
fn text_of(table: &toml::Table, key: &str) -> Result<Option<String>, ManifestError> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.chars().take(MAX_TEXT).collect())),
        Some(_) => Err(ManifestError::WrongType(key.to_owned(), "text")),
    }
}

/// Reads `api = "1.6"`.
fn api_of(raw: &str) -> Result<ApiVersion, ManifestError> {
    let parsed = raw.split_once('.').and_then(|(major, minor)| {
        let digits =
            |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(major) || !digits(minor) {
            return None;
        }
        Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?))
    });
    match parsed {
        Some((1, minor)) if minor <= API_VERSION.minor => Ok(ApiVersion::new(1, minor)),
        Some((1, minor)) => Err(ManifestError::ApiTooNew(format!("1.{minor}"))),
        _ => Err(ManifestError::ApiNotOne(quote(raw))),
    }
}

/// Reads the `capabilities` array: each name known, at most
/// [`MAX_NET_HOSTS`] hosts, repeats dropped.
fn capabilities_of(value: Option<&toml::Value>) -> Result<Vec<Capability>, ManifestError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(ManifestError::WrongType(
            "capabilities".to_owned(),
            "a list of names",
        ));
    };
    let mut out: Vec<Capability> = Vec::new();
    let mut hosts = 0usize;
    for item in items {
        let Some(name) = item.as_str() else {
            return Err(ManifestError::WrongType(
                "capabilities".to_owned(),
                "a list of names",
            ));
        };
        let cap = Capability::parse(name).map_err(|e| match e {
            CapabilityError::Unknown(x) => ManifestError::UnknownCapability(quote(&x)),
            CapabilityError::BadHost(x) => ManifestError::BadNetHost(quote(&x)),
        })?;
        if out.contains(&cap) {
            continue;
        }
        if matches!(cap, Capability::Net(_)) {
            hosts += 1;
            if hosts > MAX_NET_HOSTS {
                return Err(ManifestError::TooManyHosts);
            }
        }
        out.push(cap);
    }
    Ok(out)
}

/// A TOML value as a Rhai value, so a manifest field is read by the same
/// reader as a script's (`rhai_fields`). Depth is bounded by the TOML
/// parser's own nesting limit.
fn dynamic(value: &toml::Value) -> rhai::Dynamic {
    use rhai::Dynamic;
    match value {
        toml::Value::String(s) => Dynamic::from(s.clone()),
        toml::Value::Integer(i) => Dynamic::from(*i),
        toml::Value::Float(f) => Dynamic::from(*f),
        toml::Value::Boolean(b) => Dynamic::from(*b),
        toml::Value::Datetime(d) => Dynamic::from(d.to_string()),
        toml::Value::Array(items) => Dynamic::from_array(items.iter().map(dynamic).collect()),
        toml::Value::Table(t) => {
            let mut map = rhai::Map::new();
            for (k, v) in t {
                map.insert(k.as_str().into(), dynamic(v));
            }
            Dynamic::from_map(map)
        }
    }
}

/// Reads `[settings]`: `title` and `[[settings.field]]`, checked as a
/// registered section would be.
fn settings_of(value: Option<&toml::Value>) -> Result<Option<SettingsSection>, ManifestError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(table) = value.as_table() else {
        return Err(ManifestError::WrongType("settings".to_owned(), "a table"));
    };
    unknown(table, SETTINGS_KEYS)?;
    let mut map = rhai::Map::new();
    if let Some(title) = table.get("title") {
        map.insert("title".into(), dynamic(title));
    }
    if let Some(fields) = table.get("field") {
        map.insert("fields".into(), dynamic(fields));
    }
    let section = super::rhai_fields::settings_section(rhai::Dynamic::from_map(map))
        .map_err(|e| ManifestError::Settings(quote(&e)))?;
    let n = section.title.chars().count();
    if !(1..=MAX_SETTINGS_TITLE).contains(&n) || section.title.chars().any(char::is_control) {
        return Err(ManifestError::Settings(format!(
            "the title is 1 to {MAX_SETTINGS_TITLE} characters on one line"
        )));
    }
    crate::field::validate_fields(&section.fields)
        .map_err(|e| ManifestError::Settings(quote(&e.to_string())))?;
    Ok(Some(section))
}

/// True for an Oracle provider name: `[a-z0-9_]{1,32}`.
pub fn valid_oracle_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Reads `[[oracle]]`.
fn oracle_of(value: Option<&toml::Value>) -> Result<Vec<OracleDecl>, ManifestError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(ManifestError::WrongType(
            "oracle".to_owned(),
            "a list of tables",
        ));
    };
    if items.len() > MAX_ORACLE_DECLS {
        return Err(ManifestError::Oracle(format!(
            "at most {MAX_ORACLE_DECLS} providers"
        )));
    }
    let mut out: Vec<OracleDecl> = Vec::new();
    for item in items {
        let Some(t) = item.as_table() else {
            return Err(ManifestError::WrongType(
                "oracle".to_owned(),
                "a list of tables",
            ));
        };
        unknown(t, ORACLE_KEYS)?;
        let name = text_of(t, "name")?.ok_or_else(|| ManifestError::Missing("name".to_owned()))?;
        if !valid_oracle_name(&name) {
            return Err(ManifestError::Oracle(format!(
                "name \"{}\" not allowed (a-z 0-9 _ up to 32)",
                quote(&name)
            )));
        }
        if out.iter().any(|d| d.name == name) {
            return Err(ManifestError::Oracle(format!(
                "name \"{name}\" is declared twice"
            )));
        }
        let title = text_of(t, "title")?.unwrap_or_else(|| name.clone());
        out.push(OracleDecl { name, title });
    }
    Ok(out)
}

/// Parses and checks a `plugin.toml`. Pure, bounded, never panics; the
/// entry file is checked against the folder by the caller
/// ([`super::package`]).
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest, ManifestError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ManifestError::NotUtf8)?;
    let doc: toml::Table = toml::from_str(text).map_err(|e| ManifestError::Syntax {
        line: e.span().map_or(1, |s| line_of(text, s.start)),
        message: one_line(e.message()),
    })?;
    unknown(&doc, TOP_KEYS)?;
    let plugin = match doc.get("plugin") {
        None => return Err(ManifestError::Missing("plugin".to_owned())),
        Some(toml::Value::Table(t)) => t,
        Some(_) => return Err(ManifestError::WrongType("plugin".to_owned(), "a table")),
    };
    unknown(plugin, PLUGIN_KEYS)?;
    // Nested tables are checked before anything is missing, so an unknown
    // key is always named first.
    if let Some(toml::Value::Table(t)) = doc.get("settings") {
        unknown(t, SETTINGS_KEYS)?;
    }
    if let Some(toml::Value::Array(items)) = doc.get("oracle") {
        for t in items.iter().filter_map(toml::Value::as_table) {
            unknown(t, ORACLE_KEYS)?;
        }
    }
    if let Some(missing) = REQUIRED.iter().find(|k| !plugin.contains_key(**k)) {
        return Err(ManifestError::Missing((*missing).to_owned()));
    }
    let need = |key: &str| -> Result<String, ManifestError> {
        text_of(plugin, key)?.ok_or_else(|| ManifestError::Missing(key.to_owned()))
    };
    let id = need("id")?;
    check_id(&id)?;
    let name = need("name")?;
    let version = need("version")?;
    let api = api_of(&need("api")?)?;
    let runtime = match need("runtime")?.as_str() {
        "rhai" => Runtime::Rhai,
        "process" => return Err(ManifestError::RuntimeProcess),
        other => return Err(ManifestError::Runtime(quote(other))),
    };
    let entry = need("entry")?;
    let description = text_of(plugin, "description")?.unwrap_or_default();
    let capabilities = capabilities_of(plugin.get("capabilities"))?;
    let settings = settings_of(doc.get("settings"))?;
    let oracle = oracle_of(doc.get("oracle"))?;
    Ok(Manifest {
        id,
        name,
        version,
        api,
        description,
        runtime,
        entry,
        capabilities,
        settings,
        oracle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACME: &str = r#"
[plugin]
id          = "acme.oast"
name        = "Acme OAST"
version     = "0.3.0"
api         = "1.6"
description = "Oracle provider for Acme's interaction server"
runtime     = "rhai"
entry       = "main.rhai"
capabilities = ["oracle.provider", "net:oast.acme.example"]

[settings]
title = "Acme OAST"
[[settings.field]]
key = "server"
label = "Server"
kind = "text"
default = "oast.acme.example"
[[settings.field]]
key = "token"
label = "Token"
kind = "text"
secret = true

[[oracle]]
name = "acme"
title = "Acme OAST"
"#;

    fn err(text: &str) -> String {
        parse_manifest(text.as_bytes()).unwrap_err().to_string()
    }

    /// A minimal manifest with `extra` appended to `[plugin]`.
    fn with(extra: &str) -> String {
        format!(
            "[plugin]\nid = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi = \"1.6\"\n\
             runtime = \"rhai\"\nentry = \"main.rhai\"\n{extra}\n"
        )
    }

    #[test]
    fn the_design_example_reads_whole() {
        let m = parse_manifest(ACME.as_bytes()).unwrap();
        assert_eq!(m.id, "acme.oast");
        assert_eq!(m.api, ApiVersion::new(1, 6));
        assert_eq!(m.runtime, Runtime::Rhai);
        assert_eq!(
            m.capabilities,
            vec![
                Capability::OracleProvider,
                Capability::Net("oast.acme.example".into())
            ]
        );
        let s = m.settings.as_ref().unwrap();
        assert_eq!(s.title, "Acme OAST");
        assert_eq!(s.fields.len(), 2);
        assert!(s.fields[1].secret);
        assert_eq!(m.oracle[0].name, "acme");
        assert_eq!(m.declared_surfaces(), ["oracle", "settings"]);
    }

    #[test]
    fn every_reason_of_the_spec_is_exact() {
        assert_eq!(
            parse_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1])
                .unwrap_err()
                .to_string(),
            "plugin.toml over 64 KiB"
        );
        assert_eq!(
            parse_manifest(b"\xff\xfe").unwrap_err().to_string(),
            "plugin.toml is not UTF-8 text"
        );
        assert!(err("[plugin\n").starts_with("plugin.toml line 1: "));
        assert!(err("\n\n[plugin]\nid = \n").starts_with("plugin.toml line 4: "));
        assert_eq!(
            err(&with("colour = 1")),
            "plugin.toml: unknown field \"colour\""
        );
        assert_eq!(err("[other]\n"), "plugin.toml: unknown field \"other\"");
        assert_eq!(
            err("[plugin]\nid = \"a\"\n"),
            "plugin.toml: missing \"name\""
        );
        assert_eq!(
            err(&with("").replace("id = \"a.b\"", "id = \"A b\"")),
            "id \"A b\" not allowed (a-z 0-9 . _ - up to 64)"
        );
        assert_eq!(
            err(&with("").replace("a.b", "script.x")),
            "id \"script.x\" is reserved (script.* and hexe.*)"
        );
        assert_eq!(
            err(&with("").replace("a.b", "hexe.core")),
            "id \"hexe.core\" is reserved (script.* and hexe.*)"
        );
        assert_eq!(
            err(&with("").replace("\"1.6\"", "\"2.0\"")),
            "api \"2.0\" is not 1.x"
        );
        assert_eq!(
            err(&with("").replace("\"1.6\"", "\"1.10\"")),
            "api 1.10 needs a newer hexe"
        );
        assert_eq!(
            err(&with("").replace("\"rhai\"", "\"lua\"")),
            "runtime \"lua\" is not supported"
        );
        assert_eq!(
            err(&with("").replace("\"rhai\"", "\"process\"")),
            "runtime \"process\" needs a newer hexe"
        );
        assert_eq!(
            err(&with("capabilities = [\"histroy.read\"]")),
            "unknown capability \"histroy.read\""
        );
        assert_eq!(
            err(&with("capabilities = [\"net:*.x\"]")),
            "net:*.x not allowed (exact names, no wildcard)"
        );
        let nine: Vec<String> = (0..9).map(|i| format!("\"net:h{i}.example\"")).collect();
        assert_eq!(
            err(&with(&format!("capabilities = [{}]", nine.join(",")))),
            "more than 8 net hosts"
        );
    }

    #[test]
    fn quoted_text_is_escaped_and_cut_in_the_middle() {
        assert_eq!(quote("a\u{202e}b"), "a\\u{202e}b");
        assert_eq!(quote("a\u{200b}"), "a\\u{200b}");
        let long = format!("{}{}", "x".repeat(30), "y".repeat(30));
        let q = quote(&long);
        assert_eq!(q.chars().count(), 40);
        assert!(q.starts_with("xxxx") && q.ends_with("yyyy") && q.contains('…'));
        assert_eq!(
            err(&with("").replace("\"rhai\"", "\"\u{202e}lua\"")),
            "runtime \"\\u{202e}lua\" is not supported"
        );
    }

    #[test]
    fn eight_hosts_and_repeats_are_fine() {
        let eight: Vec<String> = (0..8).map(|i| format!("\"net:h{i}.example\"")).collect();
        let m = parse_manifest(
            with(&format!(
                "capabilities = [{}, \"secrets\", \"secrets\"]",
                eight.join(",")
            ))
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(m.capabilities.len(), 9);
    }

    #[test]
    fn a_bad_settings_field_or_oracle_name_is_refused() {
        let text = with("") + "[settings]\ntitle = \"T\"\n[[settings.field]]\nkey = \"k\"\nlabel = \"K\"\nkind = \"nope\"\n";
        assert!(
            err(&text).starts_with("plugin.toml: settings: "),
            "{}",
            err(&text)
        );
        let text = with("") + "[settings]\ntitle = \"T\"\nwat = 1\n";
        assert_eq!(err(&text), "plugin.toml: unknown field \"wat\"");
        let text = with("") + "[[oracle]]\nname = \"Bad Name\"\n";
        assert!(
            err(&text).starts_with("plugin.toml: oracle: name"),
            "{}",
            err(&text)
        );
        let text = with("") + "[[oracle]]\nname = \"a\"\nextra = 1\n";
        assert_eq!(err(&text), "plugin.toml: unknown field \"extra\"");
    }

    #[test]
    fn a_wrong_type_is_named() {
        assert_eq!(
            err(&with("").replace("name = \"A\"", "name = 5")),
            "plugin.toml: \"name\" is not text"
        );
        assert_eq!(
            err(&with("capabilities = \"secrets\"")),
            "plugin.toml: \"capabilities\" is not a list of names"
        );
    }

    #[test]
    fn deep_nesting_is_refused_not_a_stack_overflow() {
        let deep = format!("x = {}{}", "[".repeat(5000), "]".repeat(5000));
        assert!(parse_manifest(deep.as_bytes()).is_err());
        let deep = format!("x = {}1{}", "{a=".repeat(5000), "}".repeat(5000));
        assert!(parse_manifest(deep.as_bytes()).is_err());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(512))]

        /// Any bytes: parsed or refused, never a panic.
        #[test]
        fn any_bytes_never_panic(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)) {
            let _ = parse_manifest(&bytes);
        }

        /// Text that looks like a manifest, with hostile values in every
        /// slot: parsed or refused, and a reason never carries a hidden
        /// character or more than one line.
        #[test]
        fn near_manifests_never_panic(
            id in "\\PC{0,80}",
            name in "\\PC{0,200}",
            api in "\\PC{0,8}",
            cap in "\\PC{0,40}",
            entry in "\\PC{0,40}",
            junk in "\\PC{0,40}",
        ) {
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let text = format!(
                "[plugin]\nid = \"{}\"\nname = \"{}\"\nversion = \"1\"\napi = \"{}\"\n\
                 runtime = \"rhai\"\nentry = \"{}\"\ncapabilities = [\"{}\"]\n{}\n",
                esc(&id), esc(&name), esc(&api), esc(&entry), esc(&cap), junk
            );
            match parse_manifest(text.as_bytes()) {
                Ok(m) => {
                    proptest::prop_assert!(check_id(&m.id).is_ok());
                    proptest::prop_assert!(m.capabilities.len() <= 6 + MAX_NET_HOSTS);
                }
                Err(e) => {
                    let reason = e.to_string();
                    proptest::prop_assert!(!reason.contains('\n'));
                    proptest::prop_assert!(!reason.chars().any(hidden), "{reason:?}");
                }
            }
        }
    }
}
