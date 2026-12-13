//! Rhai field declarations (PC2): the one reader of a field map, shared by
//! an operation's arguments (`operations()`, `rhai_ops`) and a settings
//! section (`settings()`).
//!
//! A field is `#{ key, label, help, kind, default, secret, required }` with
//! `kind` one of
//!
//! - `"text"` (the default; `max` bytes, `hint`),
//! - `"bool"`,
//! - `"int"` (`min`, `max`, `step`, `unit`),
//! - `"float"` (`min`, `max`, `step`),
//! - `"choice"` (`choices`: an array of strings or of `#{ value, label }`),
//! - `"path"` (`dir: true` for a folder),
//! - `"list"` (`item`: `"text"`, `"int"`, `"path"` or a map such as
//!   `#{ kind: "choice", choices: [...] }`; `max_items`),
//! - `"map"` (`value`: `"text"`, `"int"` or `"bool"`; `max_entries`).
//!
//! A key that is not one of these is refused rather than ignored. The
//! result is an owned [`FieldSpec`]: nothing here keeps text for the life
//! of the process.

use rhai::{Array, Dynamic, Map};

use crate::field::{
    FieldChoice, FieldKind, FieldSpec, FieldValue, MAX_CHOICES, MAX_FIELDS, MAX_FIELD_TEXT,
    MAX_LIST_ITEMS, MAX_MAP_ENTRIES,
};

use super::rhai_bridge::{get_int, get_string};
use super::settings::SettingsSection;

/// The keys a field map may have.
const FIELD_KEYS: &[&str] = &[
    "key",
    "label",
    "help",
    "kind",
    "default",
    "max",
    "min",
    "choices",
    "secret",
    "required",
    "step",
    "unit",
    "hint",
    "dir",
    "item",
    "value",
    "max_items",
    "max_entries",
];
/// The keys a settings section map may have.
const SECTION_KEYS: &[&str] = &["title", "fields"];

/// How one caller's fields are read.
pub(super) struct FieldRules {
    /// What a field is called in a message (`argument`, `field`).
    pub(super) noun: &'static str,
    /// Largest `max` of a text field, in bytes.
    pub(super) max_text: usize,
}

/// The rules of a settings field.
const SETTING: FieldRules = FieldRules {
    noun: "field",
    max_text: MAX_FIELD_TEXT,
};

/// The text of key `key`, or `""`.
fn text(map: &Map, key: &str) -> String {
    get_string(map, key).unwrap_or_default()
}

/// The number of key `key` (a whole number counts).
fn get_float(map: &Map, key: &str) -> Option<f64> {
    let d = map.get(key)?;
    if let Ok(f) = d.as_float() {
        return Some(f);
    }
    // Exact for every whole number a script would write as a bound.
    d.as_int().ok().map(|i| i as f64)
}

/// The first key of `map` not in `known`: a declaration is refused rather
/// than a field silently ignored (QA-TX10-T4).
pub(super) fn unknown_keys(map: &Map, known: &[&str]) -> Result<(), String> {
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(k.to_string()),
        None => Ok(()),
    }
}

/// A count such as `max_items`: 1 to `most`, `most` when not given.
fn count(map: &Map, key: &str, name: &str, most: usize) -> Result<usize, String> {
    match map.get(name) {
        None => Ok(most),
        Some(d) => d
            .as_int()
            .ok()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=most).contains(n))
            .ok_or_else(|| format!("{key}: {name} is 1 to {most}")),
    }
}

/// The kind `d` names for the items of a list or the values of a table: a
/// kind name, or a map with `kind` and that kind's own keys.
fn inner_kind(d: Option<&Dynamic>, key: &str, rules: &FieldRules) -> Result<FieldKind, String> {
    let Some(d) = d else {
        return kind_of(&Map::new(), key, rules, true);
    };
    if let Some(map) = d.clone().try_cast::<Map>() {
        return kind_of(&map, key, rules, true);
    }
    let Ok(name) = d.clone().into_string() else {
        return Err(format!("{key}: an item kind is a name or a map"));
    };
    let mut map = Map::new();
    map.insert("kind".into(), name.into());
    kind_of(&map, key, rules, true)
}

/// Reads the kind of one field map. `nested` is true for the items of a
/// list or a table, which are plain values.
fn kind_of(map: &Map, key: &str, rules: &FieldRules, nested: bool) -> Result<FieldKind, String> {
    Ok(match text(map, "kind").as_str() {
        "text" | "" => {
            let most = rules.max_text;
            let max = get_int(map, "max").unwrap_or(1024);
            let max = usize::try_from(max)
                .ok()
                .filter(|m| (1..=most).contains(m))
                .ok_or_else(|| format!("{key}: max is 1 to {most}"))?;
            FieldKind::Text {
                max,
                default: text(map, "default"),
                hint: text(map, "hint"),
            }
        }
        "bool" => FieldKind::Bool {
            default: map
                .get("default")
                .and_then(|d| d.as_bool().ok())
                .unwrap_or(false),
        },
        "int" => FieldKind::Int {
            min: get_int(map, "min").unwrap_or(i64::MIN),
            max: get_int(map, "max").unwrap_or(i64::MAX),
            step: get_int(map, "step").unwrap_or(1),
            unit: text(map, "unit"),
            default: get_int(map, "default").unwrap_or(0),
        },
        "choice" => {
            let choices: Vec<FieldChoice> = map
                .get("choices")
                .and_then(|d| d.clone().try_cast::<Array>())
                .unwrap_or_default()
                .into_iter()
                .take(MAX_CHOICES)
                .filter_map(|d| {
                    if let Some(m) = d.clone().try_cast::<Map>() {
                        let value = get_string(&m, "value")?;
                        let label = get_string(&m, "label").unwrap_or_else(|| value.clone());
                        return Some(FieldChoice { value, label });
                    }
                    let value = d.into_string().ok()?;
                    Some(FieldChoice {
                        label: value.clone(),
                        value,
                    })
                })
                .collect();
            FieldKind::Choice {
                choices,
                default: text(map, "default"),
            }
        }
        "float" => FieldKind::Float {
            min: get_float(map, "min").unwrap_or(f64::MIN),
            max: get_float(map, "max").unwrap_or(f64::MAX),
            step: get_float(map, "step").unwrap_or(1.0),
            default: get_float(map, "default").unwrap_or(0.0),
        },
        "path" => FieldKind::Path {
            dir: map
                .get("dir")
                .and_then(|d| d.as_bool().ok())
                .unwrap_or(false),
            default: text(map, "default"),
        },
        "list" if !nested => FieldKind::List {
            item: Box::new(inner_kind(map.get("item"), key, rules)?),
            max_items: count(map, key, "max_items", MAX_LIST_ITEMS)?,
        },
        "map" if !nested => FieldKind::Map {
            value: Box::new(inner_kind(map.get("value"), key, rules)?),
            max_entries: count(map, key, "max_entries", MAX_MAP_ENTRIES)?,
        },
        "list" | "map" => return Err(format!("{key}: a list or a map holds plain values only")),
        other => return Err(format!("{key}: unknown kind \"{other}\"")),
    })
}

/// Reads one field declaration.
pub(super) fn field_spec(map: &Map, rules: &FieldRules) -> Result<FieldSpec, String> {
    let key = text(map, "key");
    let noun = rules.noun;
    unknown_keys(map, FIELD_KEYS).map_err(|k| format!("{noun} {key}: unknown key \"{k}\""))?;
    let flag = |k: &str| -> Result<bool, String> {
        match map.get(k) {
            None => Ok(false),
            Some(d) => d
                .as_bool()
                .map_err(|_| format!("{noun} {key}: {k} is true or false")),
        }
    };
    let (secret, required) = (flag("secret")?, flag("required")?);
    let kind = kind_of(map, &key, rules, false)?;
    Ok(FieldSpec {
        key,
        label: text(map, "label"),
        help: text(map, "help"),
        secret,
        required,
        kind,
    })
}

/// Reads what a script's `settings()` returned:
/// `#{ title, fields: [ #{ key, label, kind, … } ] }`. The error is one
/// line saying what is malformed; the registry checks the rest (keys,
/// caps, one section per plugin).
pub(super) fn settings_section(declared: Dynamic) -> Result<SettingsSection, String> {
    let Some(map) = declared.try_cast::<Map>() else {
        return Err("settings() must return a map".to_owned());
    };
    unknown_keys(&map, SECTION_KEYS).map_err(|k| format!("unknown key \"{k}\""))?;
    let Some(title) = get_string(&map, "title") else {
        return Err("the title is missing".to_owned());
    };
    let fields: Array = match map.get("fields") {
        None => Array::new(),
        Some(d) => d
            .clone()
            .try_cast::<Array>()
            .ok_or_else(|| "fields is an array of maps".to_owned())?,
    };
    if fields.len() > MAX_FIELDS {
        return Err(format!("at most {MAX_FIELDS} fields"));
    }
    let mut out = Vec::with_capacity(fields.len());
    let mut project = Vec::new();
    for (i, d) in fields.into_iter().enumerate() {
        let Some(m) = d.try_cast::<Map>() else {
            return Err(format!("field #{}: not a map", i + 1));
        };
        // `project: true` (D11) is a setting's flag, not a field's.
        let mut m = m;
        let by_project = match m.remove("project") {
            None => false,
            Some(d) => d
                .as_bool()
                .map_err(|_| format!("field #{}: project is true or false", i + 1))?,
        };
        let mut field = field_spec(&m, &SETTING)?;
        if by_project {
            project.push(field.key.clone());
        }
        if field.label.is_empty() {
            return Err(format!("field {}: the label is missing", field.key));
        }
        // An int without bounds reads as any whole number; the other caps
        // are the registry's.
        if let FieldKind::Int {
            min, max, default, ..
        } = &mut field.kind
        {
            if *min > *max || !(*min..=*max).contains(default) {
                return Err(format!("field {}: the default is out of range", field.key));
            }
        }
        out.push(field);
    }
    Ok(SettingsSection::new(title, out).with_project(project))
}

/// A field value as a script sees it: text, a number, true/false, an
/// array, a map; a byte value as a blob, a toggle as `#{ option, value }`.
pub(super) fn field_dynamic(value: &FieldValue) -> Dynamic {
    match value {
        FieldValue::Text(s) | FieldValue::Choice(s) | FieldValue::Path(s) => s.clone().into(),
        FieldValue::Bool(b) => (*b).into(),
        FieldValue::Int(n) => (*n).into(),
        FieldValue::Float(n) => (*n).into(),
        FieldValue::List(items) => Dynamic::from_array(items.iter().map(field_dynamic).collect()),
        FieldValue::Map(entries) => {
            let mut map = Map::new();
            for (k, v) in entries {
                map.insert(k.as_str().into(), field_dynamic(v));
            }
            Dynamic::from_map(map)
        }
        FieldValue::Bytes { bytes, .. } => Dynamic::from_blob(bytes.clone()),
        FieldValue::Toggle { option, value } => {
            let mut map = Map::new();
            map.insert("option".into(), option.clone().into());
            map.insert("value".into(), value.clone().into());
            Dynamic::from_map(map)
        } // `FieldValue` is non-exhaustive only for other crates.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(source: &str) -> Dynamic {
        rhai::Engine::new().eval::<Dynamic>(source).unwrap()
    }

    #[test]
    fn a_section_reads_every_kind() {
        let section = settings_section(eval(
            r#"#{ title: "Tagger", fields: [
                #{ key: "prefix", label: "Tag prefix", kind: "text", "default": "todo" },
                #{ key: "limit", label: "Rows kept", kind: "int", min: 10, max: 5000, "default": 200, unit: "rows" },
                #{ key: "ratio", label: "Ratio", kind: "float", min: 0, max: 1.0, "default": 0.5 },
                #{ key: "out", label: "Folder", kind: "path", dir: true },
                #{ key: "hosts", label: "Hosts", kind: "list", item: "text", max_items: 8 },
                #{ key: "mode", label: "Mode", kind: "choice", choices: ["a", #{ value: "b", label: "Bee" }], "default": "a" },
                #{ key: "flags", label: "Flags", kind: "map", value: "bool" },
                #{ key: "token", label: "Token", secret: true },
            ] }"#,
        ))
        .unwrap();
        assert_eq!(section.title, "Tagger");
        assert_eq!(section.fields.len(), 8);
        assert!(crate::field::validate_fields(&section.fields).is_ok());
        assert!(matches!(
            section.fields[4].kind,
            FieldKind::List { max_items: 8, .. }
        ));
        assert!(section.fields[7].secret);
        match &section.fields[5].kind {
            FieldKind::Choice { choices, .. } => assert_eq!(choices[1].label, "Bee"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_malformed_section_says_why() {
        let bad = |source: &str| settings_section(eval(source)).unwrap_err();
        assert_eq!(bad("42"), "settings() must return a map");
        assert_eq!(bad("#{ fields: [] }"), "the title is missing");
        assert_eq!(bad(r#"#{ title: "T", nope: 1 }"#), "unknown key \"nope\"");
        assert_eq!(
            bad(r#"#{ title: "T", fields: [#{ key: "a", label: "A", kind: "blob" }] }"#),
            "a: unknown kind \"blob\""
        );
        assert_eq!(
            bad(r#"#{ title: "T", fields: [#{ key: "a", label: "A", bogus: 1 }] }"#),
            "field a: unknown key \"bogus\""
        );
        assert_eq!(
            bad(
                r#"#{ title: "T", fields: [#{ key: "a", label: "A", kind: "list",
                    item: #{ kind: "list" } }] }"#
            ),
            "a: a list or a map holds plain values only"
        );
        assert_eq!(
            bad(
                r#"#{ title: "T", fields: [#{ key: "a", label: "A", kind: "int", min: 5, "default": 1 }] }"#
            ),
            "field a: the default is out of range"
        );
    }
}
