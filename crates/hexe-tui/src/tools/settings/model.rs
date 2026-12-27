//! What the Settings tool shows, computed from the loaded config and the
//! text of `config.toml` (J5, `docs/ux/settings.md` §3, §4, §8): the
//! file's raw values with their lines, unknown keys, the rows of each
//! section, and how a value reads.

use std::collections::HashMap;

use crate::config::edit::{self, EditOp, EditValue};
use crate::config::schema::{self, Kind, SectionId, Setting};

/// A value of `config.toml` as the Settings rows read it.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    /// `true` / `false`
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A string.
    Str(String),
    /// Anything else (an array, a table, a date), as written.
    Other(String),
}

impl Val {
    /// The value of raw TOML text (`3`, `"dark"`).
    pub fn parse(raw: &str) -> Self {
        match raw.trim().parse::<toml_edit::Value>() {
            Ok(toml_edit::Value::Boolean(b)) => Val::Bool(*b.value()),
            Ok(toml_edit::Value::Integer(i)) => Val::Int(*i.value()),
            Ok(toml_edit::Value::Float(f)) => Val::Float(*f.value()),
            Ok(toml_edit::Value::String(s)) => Val::Str(s.value().clone()),
            _ => Val::Other(raw.trim().to_owned()),
        }
    }

    /// The value `v` lands on in the file, as the loader reads it: what the
    /// §5.4 guards judge. Raw text is read like `key = <text>`, so `false #
    /// note` is `false` (a trailing comment cannot hide an unsafe value).
    pub fn landing(v: &EditValue) -> Self {
        match format!("v = {}", v.repr()).parse::<toml::Table>() {
            Ok(t) => t
                .get("v")
                .map_or_else(|| Val::parse(&v.repr()), Val::of_toml),
            Err(_) => Val::parse(&v.repr()),
        }
    }

    /// The value of a default from the embedded config.
    pub fn of_toml(v: &toml::Value) -> Self {
        match v {
            toml::Value::Boolean(b) => Val::Bool(*b),
            toml::Value::Integer(i) => Val::Int(*i),
            toml::Value::Float(f) => Val::Float(*f),
            toml::Value::String(s) => Val::Str(s.clone()),
            other => Val::Other(other.to_string()),
        }
    }

    /// The string, if it is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The edit value writing this value.
    pub fn to_edit(&self) -> EditValue {
        match self {
            Val::Bool(b) => EditValue::Bool(*b),
            Val::Int(i) => EditValue::Int(*i),
            Val::Float(f) => EditValue::Float(*f),
            Val::Str(s) => EditValue::Str(s.clone()),
            Val::Other(raw) => EditValue::Raw(raw.clone()),
        }
    }
}

/// A key of an editable section that the schema does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    /// The section it is listed in.
    pub section: SectionId,
    /// Its table.
    pub path: Vec<String>,
    /// The key.
    pub key: String,
    /// Its raw value.
    pub raw: String,
    /// 1-based line.
    pub line: usize,
    /// What the loader says about it.
    pub message: String,
}

impl Unknown {
    /// `mouse.colour`.
    pub fn dotted(&self) -> String {
        let mut p = self.path.join(".");
        p.push('.');
        p.push_str(&self.key);
        p
    }
}

/// `config.toml` as Settings reads it: each schema key's raw value and
/// line, and the unknown keys. `Debug` shows sizes only (secrets).
#[derive(Clone, Default, PartialEq)]
pub struct FileView {
    /// The text shown (`None`: no `config.toml`).
    pub text: Option<String>,
    /// The text does not parse (the reason): every section is read-only.
    pub unparseable: Option<String>,
    /// Raw value and line per schema key (dotted).
    pub raws: HashMap<String, (String, usize)>,
    /// Keys the schema does not know, in file order.
    pub unknown: Vec<Unknown>,
    /// The user's table, for the read-only sections.
    pub user: toml::Table,
}

impl std::fmt::Debug for FileView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileView")
            .field("bytes", &self.text.as_ref().map(String::len))
            .field("unparseable", &self.unparseable.is_some())
            .field("raws", &self.raws.len())
            .field("unknown", &self.unknown.len())
            .finish_non_exhaustive()
    }
}

/// `plugins.<key>.<field>`: the dotted key of a plugin field.
pub fn plugin_dotted(key: &str, field: &str) -> String {
    format!("{}.{key}.{field}", crate::config::registry::PLUGINS_TABLE)
}

/// Keys the loader reads that have no row of their own: aliases, and
/// `[ui] shell` (QA-2770: `"lens"` is the only shell and `"classic"` is
/// accepted and ignored with the one start-up notice, so neither is an
/// unknown key to remove; a bad value is the loader's warning), and
/// `[browser.extensions]`, whose entries are rows of their own (BX-E).
const HIDDEN: [&str; 3] = ["render.graphics", "ui.shell", "browser.extensions"];

impl FileView {
    /// Reads `text` (`None`: absent).
    pub fn build(text: Option<&str>) -> Self {
        let mut view = FileView {
            text: text.map(str::to_owned),
            ..FileView::default()
        };
        let Some(text) = text else {
            return view;
        };
        let doc = match toml_edit::ImDocument::parse(text) {
            Ok(d) => d,
            Err(e) => {
                view.unparseable = Some(crate::config::one_line(e.message()));
                return view;
            }
        };
        view.user = toml::from_str(text).unwrap_or_default();
        let registry = crate::config::registry::SettingsRegistry::builtin();
        for s in registry.all_rows().chain(std::iter::once(&GRAPHICS)) {
            if let Ok(Some(span)) = edit::locate(text, s.path, s.key) {
                if let Some(raw) = text.get(span.value.clone()) {
                    view.raws.insert(s.dotted(), (raw.to_owned(), span.line));
                }
            }
        }
        view.collect_plugins(text);
        for section in registry.builtin_sections() {
            if !section.editable() {
                continue;
            }
            let Some(root) = section.root_key() else {
                continue;
            };
            let Some(item) = doc.as_table().get(root) else {
                continue;
            };
            let Some(table) = item.as_table_like() else {
                continue;
            };
            let mut path = vec![root.to_owned()];
            collect_unknown(section, table, &mut path, text, &mut view.unknown);
        }
        view
    }

    /// PC2: the raw value and line of every key in a `[plugins.<key>]`
    /// table, under the dotted key `plugins.<key>.<field>`. Only names a
    /// plugin key or a field key may be (`a-z 0-9 _ -`) are kept, so a
    /// dotted name in the file can never pass for another table's key.
    fn collect_plugins(&mut self, text: &str) {
        use crate::config::registry::{valid_config_key, PLUGINS_TABLE};
        let Some(tables) = self.user.get(PLUGINS_TABLE).and_then(toml::Value::as_table) else {
            return;
        };
        let mut found = Vec::new();
        for (key, table) in tables.iter().take(256) {
            let Some(table) = table.as_table().filter(|_| valid_config_key(key)) else {
                continue;
            };
            for field in table.keys().take(64) {
                if !hexe_core::field::valid_field_key(field) {
                    continue;
                }
                if let Ok(Some(span)) = edit::locate(text, &[PLUGINS_TABLE, key], field) {
                    if let Some(raw) = text.get(span.value.clone()) {
                        found.push((plugin_dotted(key, field), (raw.to_owned(), span.line)));
                    }
                }
            }
        }
        self.raws.extend(found);
    }

    /// The raw value and line of `field` in `[plugins.<key>]`.
    pub fn plugin_raw(&self, key: &str, field: &str) -> Option<(&str, usize)> {
        self.raws
            .get(&plugin_dotted(key, field))
            .map(|(r, l)| (r.as_str(), *l))
    }

    /// Keys set in `[plugins.<key>]`.
    pub fn plugin_count(&self, key: &str) -> usize {
        let lead = format!("{}.{key}.", crate::config::registry::PLUGINS_TABLE);
        self.raws.keys().filter(|k| k.starts_with(&lead)).count()
    }

    /// The raw value of `setting` in the file.
    pub fn raw(&self, setting: &Setting) -> Option<&str> {
        self.raws.get(&setting.dotted()).map(|(r, _)| r.as_str())
    }

    /// The line of `setting` in the file.
    pub fn line(&self, setting: &Setting) -> Option<usize> {
        self.raws.get(&setting.dotted()).map(|(_, l)| *l)
    }
}

/// `[render] graphics`, the R2 name of `protocol` (read, never shown).
pub const GRAPHICS: Setting = Setting {
    section: SectionId::Render,
    path: &["render"],
    key: "graphics",
    label: "Protocol",
    kind: Kind::Str { hint: "" },
    applies: schema::Applies::Now,
    guard: None,
    doc: "",
    unset: None,
    heading: None,
};

fn collect_unknown(
    section: SectionId,
    table: &dyn toml_edit::TableLike,
    path: &mut Vec<String>,
    text: &str,
    out: &mut Vec<Unknown>,
) {
    for (key, item) in table.iter() {
        let refs: Vec<&str> = path.iter().map(String::as_str).collect();
        let mut dotted = path.join(".");
        dotted.push('.');
        dotted.push_str(key);
        let registry = crate::config::registry::SettingsRegistry::builtin();
        let known_leaf = registry.find(&refs, key).is_some() || HIDDEN.contains(&dotted.as_str());
        let known_table = registry.all_rows().any(|s| {
            s.path.len() > path.len()
                && s.path.get(path.len()) == Some(&key)
                && s.path.starts_with(&refs)
        });
        if known_leaf {
            continue;
        }
        if known_table {
            if let Some(sub) = item.as_table_like() {
                path.push(key.to_owned());
                collect_unknown(section, sub, path, text, out);
                path.pop();
                continue;
            }
        }
        let span = item.span();
        let raw = span
            .clone()
            .and_then(|s| text.get(s))
            .map_or_else(|| "…".to_owned(), str::to_owned);
        let line = span.map_or(0, |s| crate::config::Location::of(text, s.start).line);
        let message = crate::config::render::isolation_key(&dotted)
            .unwrap_or_else(|| "unknown key · ignored".to_owned());
        out.push(Unknown {
            section,
            path: path.clone(),
            key: key.to_owned(),
            raw,
            line,
            message,
        });
    }
}

/// What a row of the Settings pane is.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A sub-table heading (`Renderers ──`).
    Heading(&'static str),
    /// An editable setting.
    Setting(&'static Setting),
    /// A setting of a read-only section, or a value shown read-only.
    Entry {
        /// The label.
        label: String,
        /// The value as shown.
        value: String,
        /// What Copy copies.
        copy: String,
    },
    /// An unknown key (index into [`FileView::unknown`]); Del removes it.
    Unknown(usize),
    /// A `[wordlists]` entry by name (§4.6, L3): Enter edits its path,
    /// Del removes it.
    Wordlist(String),
    /// Apprentice › `API key` (AP6): not a `config.toml` key; its editor
    /// hands a masked value to the keychain.
    ApiKey,
    /// Upstream proxy › rule `n`: one item of `[upstream_proxy] rules`.
    UpstreamRule(usize),
    /// Upstream proxy › the password of the `n`-th proxy with a user name:
    /// kept in the keychain, not in `config.toml`.
    UpstreamPassword(usize),
    /// A line of text (`warn` when `warn`), not selectable.
    Note {
        /// The text.
        text: String,
        /// Drawn in `warn`.
        warn: bool,
    },
    /// A button row.
    Button(super::actions::ButtonId, &'static str),
    /// A problem of the last load (index into the problem list).
    Problem(usize),
    /// An empty line.
    Blank,
    /// Keymap editor (J2): the context picker (`‹ Recast ›`).
    KeyContext,
    /// Keymap editor: the search field.
    KeySearch,
    /// Keymap editor: an action's keys in a context (index into the
    /// editor's rows, [`super::keys::Keys::rows`]).
    Binding(usize),
    /// A field of the shown plugin section (PC2; index into its fields).
    Plugin(usize),
    /// Tutorial › a live tip and its box (Q8; index into
    /// [`crate::tutorial::model::tips`]): not a `config.toml` key, its
    /// state is the tutorial's progress file.
    Tip(usize),
    /// Proxy › a match-and-replace rule (MR; index into
    /// [`super::rules::RulesState::rows`]): not a `config.toml` key, it
    /// lives in `hooks.toml`.
    Rule(usize),
    /// Browser › an extension of `[browser.extensions]` by name (BX-E):
    /// Space turns it on or off for the project, Enter edits its folder,
    /// Del removes it.
    Extension(String),
}

impl Row {
    /// True for rows the selection stops on.
    pub fn selectable(&self) -> bool {
        matches!(
            self,
            Row::Setting(_)
                | Row::Entry { .. }
                | Row::Unknown(_)
                | Row::Wordlist(_)
                | Row::ApiKey
                | Row::UpstreamRule(_)
                | Row::UpstreamPassword(_)
                | Row::Button(..)
                | Row::Problem(_)
                | Row::KeyContext
                | Row::KeySearch
                | Row::Binding(_)
                | Row::Tip(_)
                | Row::Plugin(_)
                | Row::Rule(_)
                | Row::Extension(_)
        )
    }
}

/// One problem of the last load (§8.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// An error (else a warning).
    pub error: bool,
    /// `config.toml:12` or `keymap.toml`.
    pub place: String,
    /// The loader's message.
    pub message: String,
    /// The section and row key it maps to, if any.
    pub jump: Option<(SectionId, String)>,
    /// PC2: the plugin section (config key) and field it maps to.
    pub plugin: Option<(String, String)>,
}

/// The op that writes `val` for `setting`: removes the key when it is the
/// default (Settings never writes a default explicitly, §1).
pub fn op_for(setting: &Setting, val: &Val) -> EditOp {
    let default = schema::default_of(setting).map(Val::of_toml);
    let is_default = match (&default, val) {
        (Some(d), v) => d == v,
        (None, Val::Str(s)) => s.is_empty(),
        _ => false,
    };
    if is_default {
        EditOp::Remove
    } else {
        EditOp::Set(val.to_edit())
    }
}

/// A list row's value (`["a", "b"]`) as the comma-separated text it is
/// shown and edited as (`a, b`); `None` when it is not a list of strings.
pub fn list_text(raw: &str) -> Option<String> {
    match raw.trim().parse::<toml_edit::Value>() {
        Ok(toml_edit::Value::Array(a)) => {
            let mut items = Vec::new();
            for v in a.iter() {
                items.push(v.as_str()?.to_owned());
            }
            Some(items.join(", "))
        }
        _ => None,
    }
}

/// Comma-separated `text` as the TOML array a list row writes (items
/// trimmed, empty ones dropped).
pub fn list_toml(text: &str) -> String {
    let items: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| toml_edit::Value::from(t).to_string().trim().to_owned())
        .collect();
    format!("[{}]", items.join(", "))
}

/// The raw text `op` leaves in the file (`None`: absent).
pub fn raw_after(op: &EditOp) -> Option<String> {
    match op {
        EditOp::Set(v) => Some(v.repr()),
        EditOp::Restore(r) => Some(crate::config::edit::EditValue::Raw(r.value.clone()).repr()),
        EditOp::Remove => None,
    }
}

/// Shows control and invisible characters as `\xNN` / `\u{…}` (§4.4).
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let invisible = matches!(c as u32,
            0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfeff | 0xad);
        if c.is_control() && (c as u32) < 0x100 {
            out.push_str(&format!("\\x{:02x}", c as u32));
        } else if c.is_control() || invisible {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// `n` with thousands kept as written (`5000`), plus its unit.
pub fn number(v: i64, unit: &str) -> String {
    if unit.is_empty() {
        v.to_string()
    } else {
        format!("{v} {unit}")
    }
}

/// A float as the row shows it (`0.75`).
pub fn float(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0');
    let s = s
        .strip_suffix('.')
        .map_or_else(|| s.to_owned(), |x| format!("{x}.0"));
    s
}

/// The range hint (`1–100`).
pub fn range_hint(kind: &Kind) -> Option<String> {
    match kind {
        Kind::Int { min, max, .. } | Kind::AutoOrInt { min, max } => Some(format!("{min}–{max}")),
        Kind::Float { min, max, .. } => Some(format!("{}–{}", float(*min), float(*max))),
        Kind::Str { hint } if !hint.is_empty() => Some((*hint).to_owned()),
        _ => None,
    }
}

/// The loader message as the row shows it (§5.2): without the
/// `config.toml:L:C: ` prefix, the `[section] key = v ` lead and the
/// `; using …` tail (Settings refuses, it does not clamp).
pub fn inline_message(message: &str) -> String {
    let mut m = message;
    if let Some(i) = m.find("; using ") {
        m = &m[..i];
    }
    if m.starts_with('[') {
        if let Some(close) = m.find("] ") {
            let rest = &m[close + 2..];
            // `[render] pdf.max_pages = 500 is over …` → `500 is over …`.
            if let Some(eq) = rest.find(" = ") {
                if !rest[..eq].contains(' ') {
                    return rest[eq + 3..].to_owned();
                }
            }
            // `[ui] theme `x` is not …` keeps its key: it names the value.
        }
    }
    m.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_parse_and_escape() {
        assert_eq!(Val::parse("3"), Val::Int(3));
        assert_eq!(Val::parse(" \"dark\" "), Val::Str("dark".into()));
        assert_eq!(Val::parse("true"), Val::Bool(true));
        assert_eq!(Val::parse("0.5"), Val::Float(0.5));
        assert_eq!(Val::parse("[1]"), Val::Other("[1]".into()));
        assert_eq!(escape("a\u{1b}b\u{202e}c"), "a\\x1bb\\u{202e}c");
        assert_eq!(float(0.75), "0.75");
        assert_eq!(float(1.0), "1.0");
        assert_eq!(float(0.8), "0.8");
    }

    #[test]
    fn loader_messages_lose_prefix_and_tail() {
        assert_eq!(
            inline_message("[render] pdf.max_pages = 500 is over the hard maximum 20; using 20"),
            "500 is over the hard maximum 20"
        );
        assert_eq!(
            inline_message("0 is out of range 1..=100"),
            "0 is out of range 1..=100"
        );
        assert_eq!(
            inline_message("[ui] theme `sepia` is not auto, dark, light or ansi; using auto"),
            "[ui] theme `sepia` is not auto, dark, light or ansi"
        );
    }

    #[test]
    fn the_file_view_finds_raws_and_unknown_keys() {
        let text = "[mouse]\nscroll_lines = 5\ncolour = 1\n[render]\nno_sandbox = true\ngraphics = \"kitty\"\n[render.pdf]\ndpi = 90\nzoom = 2\n";
        let v = FileView::build(Some(text));
        assert_eq!(v.raws.get("mouse.scroll_lines"), Some(&("5".to_owned(), 2)));
        assert_eq!(v.raws.get("render.pdf.dpi"), Some(&("90".to_owned(), 8)));
        assert!(v.raws.contains_key("render.graphics"));
        let unknown: Vec<String> = v.unknown.iter().map(Unknown::dotted).collect();
        assert_eq!(
            unknown,
            ["mouse.colour", "render.no_sandbox", "render.pdf.zoom"]
        );
        assert!(
            v.unknown[1].message.contains("always on"),
            "{:?}",
            v.unknown[1]
        );
        assert_eq!(v.unknown[0].line, 3);
        let bad = FileView::build(Some("[mouse\n"));
        assert!(bad.unparseable.is_some());
    }

    /// QA-2770: `[ui] shell` is read by the loader (`"lens"`, or the
    /// removed `"classic"` with its one notice), never an unknown key with a
    /// Remove button, while a real unknown key beside it still is.
    #[test]
    fn the_shell_key_is_not_an_unknown_key() {
        for value in ["lens", "classic"] {
            let text = format!("[ui]\nshell = \"{value}\"\nshelll = 1\n");
            let v = FileView::build(Some(&text));
            let unknown: Vec<String> = v.unknown.iter().map(Unknown::dotted).collect();
            assert_eq!(unknown, ["ui.shelll"], "{value}");
        }
    }

    #[test]
    fn defaults_are_removed_not_written() {
        let s = schema::find(&["mouse"], "scroll_lines").unwrap();
        assert_eq!(op_for(s, &Val::Int(3)), EditOp::Remove);
        assert_eq!(op_for(s, &Val::Int(4)), EditOp::Set(EditValue::Int(4)));
        let t = schema::find(&["oracle"], "token").unwrap();
        assert_eq!(op_for(t, &Val::Str(String::new())), EditOp::Remove);
    }
}

#[cfg(test)]
mod list_tests {
    use super::{list_text, list_toml};

    /// SC2: a list row round-trips through its comma-separated text.
    #[test]
    fn a_list_row_reads_and_writes_comma_separated_text() {
        assert_eq!(
            list_text(r#"["https://a.test", "https://b.test"]"#).as_deref(),
            Some("https://a.test, https://b.test")
        );
        assert_eq!(list_text("[]").as_deref(), Some(""));
        assert_eq!(list_text("3"), None);
        assert_eq!(list_text("[1, 2]"), None);
        let raw = list_toml(" https://a.test ,, \"q\" ");
        // toml_edit writes a quote-holding item as a literal string.
        assert_eq!(raw, r#"["https://a.test", '"q"']"#);
        assert_eq!(list_text(&raw).as_deref(), Some("https://a.test, \"q\""));
    }
}
