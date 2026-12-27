//! `project.toml`: the project manifest.
//!
//! ```toml
//! format = "hexe.project"
//! schema = 1
//! id = "0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42"
//! name = "acme"
//! created = "2026-10-31T09:12:44Z"
//!
//! [settings]   # per-project overrides; `[settings.render]` layers over
//!              # the global `[render]` (R10)
//!
//! [coven]      # reserved for the Coven link (CO3); hexe never reads it
//! ```
//!
//! Manifests written before the Co-op → Coven rename have `[coop]`
//! ([`LEGACY_COVEN_KEY`]) instead: it is read as `[coven]` and written
//! back as `[coven]`. If both are present `[coven]` wins and a non-empty
//! `[coop]` is kept verbatim as an unknown key, so nothing is lost.
//!
//! `format` tells a hexe manifest from any other `project.toml`; a file
//! with another (or no) `format` is foreign and refused, never rewritten.
//! `schema` is the manifest version: an older one is brought up to
//! [`SCHEMA_VERSION`] by [`MIGRATIONS`] (on the raw TOML table, so keys a
//! migration does not know survive), a newer one is refused so an older
//! hexe never downgrades a project.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The manifest's file name inside a project directory.
pub const MANIFEST_FILE: &str = "project.toml";
/// The `format` value of a hexe manifest.
pub const FORMAT: &str = "hexe.project";
/// The Coven link table's key.
pub const COVEN_KEY: &str = "coven";
/// The Coven link table's key before the Co-op → Coven rename (read as
/// [`COVEN_KEY`], never written).
pub const LEGACY_COVEN_KEY: &str = "coop";
/// The manifest schema this build writes.
pub const SCHEMA_VERSION: u32 = 1;
/// Largest manifest written (bytes); it is a few lines.
pub const MAX_MANIFEST: u64 = 64 * 1024;
/// Largest manifest read (bytes): earlier builds wrote one over
/// [`MAX_MANIFEST`], and it must still open (CRASHFILES-7). A larger one
/// refuses the project and is left as it is.
pub const MAX_MANIFEST_READ: u64 = 1024 * 1024;
/// Longest project name kept (chars).
pub const MAX_NAME_CHARS: usize = 64;

/// One migration step: turns a schema `n` table into schema `n + 1`.
pub type Migration = fn(&mut toml::Table) -> Result<(), String>;

/// Migrations by source schema: `MIGRATIONS[i]` turns schema `i + 1` into
/// `i + 2`. Schema 1 is the first, so there are none yet; a schema 2 adds
/// its step here and bumps [`SCHEMA_VERSION`].
pub const MIGRATIONS: &[Migration] = &[];

/// A project's stable identity: a random (v4) UUID, generated once.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectId([u8; 16]);

impl ProjectId {
    /// A fresh random id (UUID version 4) from the system's CSPRNG.
    pub fn random() -> Result<Self, String> {
        use ring::rand::SecureRandom;
        let mut b = [0u8; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut b)
            .map_err(|_| "no system randomness".to_owned())?;
        // Version 4, RFC 4122 variant.
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        Ok(Self(b))
    }

    /// The 16 bytes.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Display for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ProjectId({self})")
    }
}

impl FromStr for ProjectId {
    type Err = String;

    /// The hyphenated form (`8-4-4-4-12` hex digits, either case).
    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("not a UUID: {:?}", s.chars().take(40).collect::<String>());
        let groups: Vec<&str> = s.split('-').collect();
        if groups.iter().map(|g| g.len()).collect::<Vec<_>>() != [8, 4, 4, 4, 12] {
            return Err(bad());
        }
        let hex: String = groups.concat();
        let mut out = [0u8; 16];
        for (i, slot) in out.iter_mut().enumerate() {
            let pair = hex.get(i * 2..i * 2 + 2).ok_or_else(bad)?;
            *slot = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
        }
        Ok(Self(out))
    }
}

impl Serialize for ProjectId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ProjectId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// The parsed manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Repr {
    format: String,
    schema: u32,
    id: ProjectId,
    name: String,
    created: String,
    #[serde(default)]
    settings: toml::Table,
    #[serde(default)]
    coven: toml::Table,
}

/// A project manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// Stable identity (never changes once written).
    pub id: ProjectId,
    /// Display name (the directory name unless renamed).
    pub name: String,
    /// When the project was created (RFC 3339, UTC).
    pub created: String,
    /// Schema version as read (after migration: [`SCHEMA_VERSION`]).
    pub schema: u32,
    /// Per-project setting overrides (`[settings]`). `[settings.render]`
    /// layers over the global `[render]` (R10); other keys are reserved and
    /// kept verbatim.
    pub settings: toml::Table,
    /// The Coven link (`[coven]`); reserved for CO3, written empty, kept
    /// as found, never read.
    pub coven: toml::Table,
    /// Top-level keys this build does not know (kept when rewritten).
    extra: toml::Table,
}

/// Why a manifest is not usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// Not TOML, or a hexe manifest with missing or invalid fields: set it
    /// aside and start afresh.
    Corrupt(String),
    /// Valid TOML that is not a hexe manifest (`format` names something
    /// else, or is missing): never touched.
    Foreign(String),
    /// Written by a newer hexe (`schema` above [`SCHEMA_VERSION`]).
    TooNew(u32),
    /// A migration step failed.
    Migration {
        /// The schema it started from.
        from: u32,
        /// What went wrong.
        reason: String,
    },
    /// Over [`MAX_MANIFEST_READ`] (this many bytes): never touched, so its
    /// id and settings are not lost.
    TooLarge(u64),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(e) => write!(f, "unreadable project manifest: {e}"),
            Self::Foreign(what) => write!(f, "not a hexe project manifest ({what})"),
            Self::TooNew(v) => write!(
                f,
                "project schema {v} is newer than this hexe supports ({SCHEMA_VERSION}); update hexe"
            ),
            Self::Migration { from, reason } => {
                write!(f, "project schema {from} could not be migrated: {reason}")
            }
            Self::TooLarge(n) => write!(
                f,
                "{MANIFEST_FILE} is too large ({} KiB, at most {} KiB); it was left as it is, shorten it to open the project",
                n.div_ceil(1024),
                MAX_MANIFEST_READ / 1024
            ),
        }
    }
}

/// What reading a manifest did besides parsing it.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    /// The manifest, at [`SCHEMA_VERSION`].
    pub manifest: Manifest,
    /// The schema it was written in, when a migration ran (the caller
    /// rewrites the file).
    pub migrated_from: Option<u32>,
}

/// Keeps a name displayable: control characters become spaces, it is
/// trimmed and cut to [`MAX_NAME_CHARS`].
pub fn clean_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_NAME_CHARS)
        .collect();
    s.trim().to_owned()
}

/// The project id of a manifest that does not parse as a whole, if it
/// still can be read: the `id` key of a TOML table, else the first
/// `id = "<uuid>"` line. Keeps a project's identity (and a later Coven
/// link) across a damaged manifest.
pub fn salvage_id(text: &str) -> Option<ProjectId> {
    if let Ok(table) = toml::from_str::<toml::Table>(text) {
        return match table.get("id") {
            Some(toml::Value::String(s)) => s.parse().ok(),
            _ => None,
        };
    }
    text.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("id")?;
        let rest = rest.trim_start().strip_prefix('=')?.trim();
        let quoted = rest
            .strip_prefix('"')
            .and_then(|r| r.split('"').next())
            .or_else(|| rest.strip_prefix('\'').and_then(|r| r.split('\'').next()))?;
        quoted.parse().ok()
    })
}

/// Now, as RFC 3339 UTC to the second.
pub fn now_rfc3339() -> String {
    let now = time::OffsetDateTime::now_utc();
    let now = now.replace_nanosecond(0).unwrap_or(now);
    now.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

/// The top-level table that marks the example project (Q7,
/// `docs/design/tour-demo.md` §2): `[example] shop = 1`.
pub const EXAMPLE_TABLE: &str = "example";

impl Manifest {
    /// True if this is the example project (`[example] shop = 1`).
    pub fn is_example(&self) -> bool {
        self.extra
            .get(EXAMPLE_TABLE)
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get("shop"))
            .and_then(toml::Value::as_integer)
            == Some(1)
    }

    /// Marks this manifest as the example project's.
    pub fn mark_example(&mut self) {
        let mut t = toml::Table::new();
        t.insert("shop".into(), toml::Value::Integer(1));
        self.extra
            .insert(EXAMPLE_TABLE.into(), toml::Value::Table(t));
    }

    /// A new manifest with a fresh id, created now.
    pub fn new(name: &str) -> Result<Self, String> {
        Ok(Self {
            id: ProjectId::random()?,
            name: clean_name(name),
            created: now_rfc3339(),
            schema: SCHEMA_VERSION,
            settings: toml::Table::new(),
            coven: toml::Table::new(),
            extra: toml::Table::new(),
        })
    }

    /// Parses manifest text, migrating an older schema with [`MIGRATIONS`].
    pub fn parse(text: &str) -> Result<Parsed, ManifestError> {
        Self::parse_with(text, SCHEMA_VERSION, MIGRATIONS)
    }

    /// [`Self::parse`] against a given current schema and migration list
    /// (the hook tests drive).
    pub fn parse_with(
        text: &str,
        current: u32,
        migrations: &[Migration],
    ) -> Result<Parsed, ManifestError> {
        let mut table: toml::Table =
            toml::from_str(text).map_err(|e| ManifestError::Corrupt(first_line(&e.to_string())))?;
        match table.get("format") {
            Some(toml::Value::String(f)) if f == FORMAT => {}
            Some(toml::Value::String(f)) => {
                return Err(ManifestError::Foreign(format!(
                    "format {:?}",
                    f.chars().take(40).collect::<String>()
                )))
            }
            Some(_) => return Err(ManifestError::Foreign("format is not a string".into())),
            None => return Err(ManifestError::Foreign("no format key".into())),
        }
        let schema = match table.get("schema") {
            Some(toml::Value::Integer(n)) => u32::try_from(*n)
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| ManifestError::Corrupt(format!("bad schema {n}")))?,
            _ => return Err(ManifestError::Corrupt("missing schema".into())),
        };
        if schema > current {
            return Err(ManifestError::TooNew(schema));
        }
        let mut migrated_from = None;
        let mut at = schema;
        while at < current {
            let step = usize::try_from(at - 1)
                .ok()
                .and_then(|i| migrations.get(i))
                .ok_or_else(|| ManifestError::Migration {
                    from: at,
                    reason: "no migration step".into(),
                })?;
            step(&mut table).map_err(|reason| ManifestError::Migration { from: at, reason })?;
            at += 1;
            table.insert("schema".into(), toml::Value::Integer(i64::from(at)));
            migrated_from.get_or_insert(schema);
        }
        Self::from_table(table).map(|manifest| Parsed {
            manifest,
            migrated_from,
        })
    }

    fn from_table(mut table: toml::Table) -> Result<Self, ManifestError> {
        // Pre-rename `[coop]`: becomes `[coven]` unless that exists; a
        // losing non-empty one stays an unknown key (kept when rewritten).
        if let Some(old) = table.remove(LEGACY_COVEN_KEY) {
            if !table.contains_key(COVEN_KEY) {
                table.insert(COVEN_KEY.into(), old);
            } else if !matches!(&old, toml::Value::Table(t) if t.is_empty()) {
                table.insert(LEGACY_COVEN_KEY.into(), old);
            }
        }
        const KNOWN: [&str; 7] = [
            "format", "schema", "id", "name", "created", "settings", "coven",
        ];
        let mut extra = toml::Table::new();
        let unknown: Vec<String> = table
            .keys()
            .filter(|k| !KNOWN.contains(&k.as_str()))
            .cloned()
            .collect();
        for k in unknown {
            if let Some(v) = table.remove(&k) {
                extra.insert(k, v);
            }
        }
        let repr: Repr = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| ManifestError::Corrupt(first_line(&e.to_string())))?;
        let name = clean_name(&repr.name);
        Ok(Self {
            id: repr.id,
            name,
            created: repr.created,
            schema: repr.schema,
            settings: repr.settings,
            coven: repr.coven,
            extra,
        })
    }

    /// The manifest as written to `project.toml` (a header comment, then
    /// the keys; unknown keys kept).
    pub fn to_toml(&self) -> Result<String, String> {
        let repr = Repr {
            format: FORMAT.to_owned(),
            schema: self.schema,
            id: self.id,
            name: self.name.clone(),
            created: self.created.clone(),
            settings: self.settings.clone(),
            coven: self.coven.clone(),
        };
        // The struct keeps the documented key order; keys this build does
        // not know can only be merged through a table (sorted keys).
        let body = if self.extra.is_empty() {
            toml::to_string(&repr).map_err(|e| e.to_string())?
        } else {
            let mut table = match toml::Value::try_from(repr).map_err(|e| e.to_string())? {
                toml::Value::Table(t) => t,
                _ => return Err("manifest did not serialise to a table".into()),
            };
            for (k, v) in &self.extra {
                table.entry(k.clone()).or_insert_with(|| v.clone());
            }
            toml::to_string(&table).map_err(|e| e.to_string())?
        };
        Ok(format!(
            "# hexe project manifest. Written by hexe; the id must not change.\n\n{body}"
        ))
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_salvaged_from_a_damaged_manifest() {
        let id = "0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42";
        // Valid TOML missing fields.
        let partial = format!("format = \"hexe.project\"\nid = \"{id}\"\n");
        assert_eq!(salvage_id(&partial).map(|i| i.to_string()), Some(id.into()));
        // Not TOML at all, the id line intact.
        let broken = format!("format = \"hexe.project\nschema = [[\n  id = '{id}'\n");
        assert_eq!(salvage_id(&broken).map(|i| i.to_string()), Some(id.into()));
        for none in ["", "[[", "id = \"nope\"", "identity = \"x\"", "id = 5"] {
            assert_eq!(salvage_id(none), None, "{none:?}");
        }
    }

    #[test]
    fn ids_are_v4_and_round_trip() -> Result<(), String> {
        let id = ProjectId::random()?;
        let s = id.to_string();
        assert_eq!(s.len(), 36);
        assert_eq!(s.chars().nth(14), Some('4'));
        assert!(matches!(s.chars().nth(19), Some('8' | '9' | 'a' | 'b')));
        assert_eq!(s.parse::<ProjectId>()?, id);
        assert_eq!(s.to_uppercase().parse::<ProjectId>()?, id);
        assert_ne!(ProjectId::random()?, id);
        for bad in [
            "",
            "x",
            "0b5f3c3e6f0e4d7a9d352a0c4f7e1b42",
            "0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1bzz",
            "0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b4é",
        ] {
            assert!(bad.parse::<ProjectId>().is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn a_new_manifest_round_trips_with_empty_reserved_tables() -> Result<(), String> {
        let m = Manifest::new("acme")?;
        let text = m.to_toml()?;
        assert!(text.contains("format = \"hexe.project\""));
        assert!(text.contains("[settings]"));
        assert!(text.contains("[coven]"));
        let back = Manifest::parse(&text).map_err(|e| e.to_string())?;
        assert_eq!(back.manifest, m);
        assert_eq!(back.migrated_from, None);
        assert!(back.manifest.coven.is_empty());
        Ok(())
    }

    #[test]
    fn garbage_is_corrupt_and_other_files_are_foreign() {
        assert!(matches!(
            Manifest::parse("not = [toml"),
            Err(ManifestError::Corrupt(_))
        ));
        assert!(matches!(
            Manifest::parse("[package]\nname = \"x\"\n"),
            Err(ManifestError::Foreign(_))
        ));
        assert!(matches!(
            Manifest::parse("format = \"other\"\nschema = 1\n"),
            Err(ManifestError::Foreign(_))
        ));
        // A hexe manifest with a broken id is corrupt, not foreign.
        assert!(matches!(
            Manifest::parse(
                "format = \"hexe.project\"\nschema = 1\nid = \"nope\"\nname = \"a\"\ncreated = \"x\"\n"
            ),
            Err(ManifestError::Corrupt(_))
        ));
        assert!(matches!(
            Manifest::parse("format = \"hexe.project\"\n"),
            Err(ManifestError::Corrupt(_))
        ));
    }

    /// A manifest under a foreign `format` is refused, never adopted.
    #[test]
    fn a_foreign_format_manifest_is_refused() -> Result<(), String> {
        let m = Manifest::new("acme")?;
        let old = m.to_toml()?.replace(FORMAT, "other.project");
        assert!(matches!(
            Manifest::parse(&old),
            Err(ManifestError::Foreign(_))
        ));
        assert!(m.to_toml()?.contains("format = \"hexe.project\""));
        Ok(())
    }

    #[test]
    fn a_newer_schema_is_refused() {
        assert_eq!(
            Manifest::parse("format = \"hexe.project\"\nschema = 99\n"),
            Err(ManifestError::TooNew(99))
        );
    }

    fn v1() -> Result<String, String> {
        Manifest::new("old")?.to_toml()
    }

    fn rename_step(t: &mut toml::Table) -> Result<(), String> {
        t.insert("name".into(), toml::Value::String("migrated".into()));
        Ok(())
    }

    fn failing_step(_: &mut toml::Table) -> Result<(), String> {
        Err("boom".into())
    }

    #[test]
    fn the_migration_hook_runs_each_step_in_order() -> Result<(), String> {
        let parsed = Manifest::parse_with(&v1()?, 2, &[rename_step]).map_err(|e| e.to_string())?;
        assert_eq!(parsed.migrated_from, Some(1));
        assert_eq!(parsed.manifest.schema, 2);
        assert_eq!(parsed.manifest.name, "migrated");
        assert!(matches!(
            Manifest::parse_with(&v1()?, 2, &[failing_step]),
            Err(ManifestError::Migration { from: 1, .. })
        ));
        assert!(matches!(
            Manifest::parse_with(&v1()?, 3, &[rename_step]),
            Err(ManifestError::Migration { from: 2, .. })
        ));
        Ok(())
    }

    #[test]
    fn unknown_keys_and_coven_contents_survive_a_rewrite() -> Result<(), String> {
        let text = format!(
            "{}\nfuture = 1\n",
            v1()?.replace("[coven]", "[coven]\nurl = \"x\"")
        );
        let m = Manifest::parse(&text).map_err(|e| e.to_string())?.manifest;
        let again = Manifest::parse(&m.to_toml()?)
            .map_err(|e| e.to_string())?
            .manifest;
        assert_eq!(again, m);
        assert!(m.to_toml()?.contains("future = 1"));
        Ok(())
    }

    /// A manifest written before the Co-op → Coven rename, its link table
    /// still `[coop]`.
    const PRE_COVEN: &str = "# hexe project manifest. Written by hexe; the id must not change.

format = \"hexe.project\"
schema = 1
id = \"0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42\"
name = \"acme\"
created = \"2026-10-31T09:12:44Z\"

[settings]

[coop]
url = \"https://coven.example\"
pin = \"sha256/abc\"
";

    #[test]
    fn an_old_coop_table_is_read_as_coven_and_written_as_coven() -> Result<(), String> {
        let parsed = Manifest::parse(PRE_COVEN).map_err(|e| e.to_string())?;
        assert_eq!(parsed.migrated_from, None);
        let m = parsed.manifest;
        assert_eq!(
            m.coven.get("url").and_then(|v| v.as_str()),
            Some("https://coven.example")
        );
        assert_eq!(
            m.coven.get("pin").and_then(|v| v.as_str()),
            Some("sha256/abc")
        );
        let text = m.to_toml()?;
        assert!(text.contains("[coven]"), "{text}");
        assert!(!text.contains("[coop]"), "{text}");
        let again = Manifest::parse(&text).map_err(|e| e.to_string())?.manifest;
        assert_eq!(again, m);
        Ok(())
    }

    #[test]
    fn an_empty_old_coop_table_reads_as_an_empty_coven() -> Result<(), String> {
        let text = v1()?.replace("[coven]", "[coop]");
        assert!(!text.contains("[coven]"));
        let m = Manifest::parse(&text).map_err(|e| e.to_string())?.manifest;
        assert!(m.coven.is_empty());
        let out = m.to_toml()?;
        assert!(out.contains("[coven]") && !out.contains("coop"), "{out}");
        Ok(())
    }

    #[test]
    fn coven_wins_over_coop_and_coop_is_not_lost() -> Result<(), String> {
        let text = format!("{PRE_COVEN}\n[coven]\nurl = \"https://new.example\"\n");
        let m = Manifest::parse(&text).map_err(|e| e.to_string())?.manifest;
        assert_eq!(
            m.coven.get("url").and_then(|v| v.as_str()),
            Some("https://new.example")
        );
        let out = m.to_toml()?;
        assert!(out.contains("https://new.example"), "{out}");
        // The losing old table survives the rewrite untouched.
        assert!(
            out.contains("[coop]") && out.contains("https://coven.example"),
            "{out}"
        );
        let again = Manifest::parse(&out).map_err(|e| e.to_string())?.manifest;
        assert_eq!(again, m);
        // An empty losing `[coop]` is simply dropped.
        let text = format!("{}\n[coop]\n", v1()?);
        let out = Manifest::parse(&text)
            .map_err(|e| e.to_string())?
            .manifest
            .to_toml()?;
        assert!(!out.contains("coop"), "{out}");
        Ok(())
    }

    #[test]
    fn a_non_table_coop_is_still_corrupt() {
        let text = "format = \"hexe.project\"\nschema = 1\n\
                    id = \"0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42\"\n\
                    name = \"acme\"\ncreated = \"2026-10-31T09:12:44Z\"\ncoop = 5\n";
        assert!(matches!(
            Manifest::parse(text),
            Err(ManifestError::Corrupt(_))
        ));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name(" a\u{1b}[31mb "), "a [31mb");
        assert_eq!(clean_name(&"x".repeat(100)).len(), MAX_NAME_CHARS);
    }

    proptest::proptest! {
        /// Any text, and a real manifest with a piece replaced: a manifest
        /// or an error, never a panic; what parses is written and read back.
        #[test]
        fn any_manifest_is_read_without_a_panic(
            junk in "\\PC{0,200}",
            at in 0usize..200,
            len in 0usize..40,
            with in "[ -~\n]{0,20}",
        ) {
            let _ = Manifest::parse(&junk);
            let _ = salvage_id(&junk);
            let mut text = "format = \"hexe.project\"\nschema = 1\n\
                id = \"0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42\"\nname = \"acme\"\n\
                created = \"2026-10-31T09:12:44Z\"\n[settings]\nx = 3\n[coven]\ny = 1\n"
                .to_owned();
            let at = at.min(text.len());
            text.replace_range(at..(at + len).min(text.len()), &with);
            let _ = salvage_id(&text);
            if let Ok(p) = Manifest::parse(&text) {
                let out = p.manifest.to_toml();
                proptest::prop_assert!(out.is_ok_and(|t| Manifest::parse(&t).is_ok()));
            }
        }
    }
}
