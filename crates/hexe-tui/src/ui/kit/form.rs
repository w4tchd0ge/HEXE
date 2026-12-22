//! The shared field widget (PC2, `docs/arch/plugin-contributions.md` §6.1,
//! `docs/ux/settings.md` §18.3): how a [`FieldSpec`] and its value read,
//! are validated and are edited, wherever a form shows one.
//!
//! Pure: nothing here does I/O. A caller lays the row out
//! ([`pieces`] gives the value widget as styled parts with what a click on
//! each does, [`hint`] the right-edge text), keeps its own selection and
//! input line, and applies the edits ([`parse_input`], [`step`], the list
//! and map operations). Values are checked by the one validator
//! ([`FieldSpec::parse`]), so a message shown while typing is the one a
//! bad value in a file gets.
//!
//! Callers: Settings' plugin sections (rows, the list and map editor) and
//! the Transmuter recipe form (the four kinds it could not edit before:
//! numbers, paths, lists, tables). Plugin Form panes and Ask dialogs
//! follow (PC4).
//!
//! **A path field completes on Tab** (rule 12: behaviour belongs to the
//! role). [`PathComplete`] is the one Tab completion of a `Field(Path)`:
//! the caller keeps one beside the field's line, asks through it (the
//! engine's [`crate::engine::assets::AssetsApi::complete`], off the UI
//! thread), hands it the answer (a stale one is dropped) and shows its
//! [`CompletionNote`]. The tree side is
//! [`crate::ui::roles::field::with_complete`]; the key side is the
//! dispatcher's [`crate::dispatch::ROLE_KEYS`].

use hexe_core::assets::Completion;
use hexe_core::field::{FieldKind, FieldSpec, FieldValue};

use crate::config::edit::basic_string;
use crate::engine::assets::AssetsReply;
use crate::engine::RequestId;
use crate::line_input::LineInput;
use crate::tools::proxy::columns;
use crate::ui::{ellipsize, width};

/// The mark every plugin-fed row carries.
pub const PLUGIN_MARK: &str = "◇";

/// Characters a status cell or a marker starts with: stripped from the
/// start of plugin text, so no label begins like one of hexe's own cells.
const MARKS: &[char] = &[
    '◇', '◆', '▸', '◂', '•', '✓', '✗', '!', '↻', '~', '…', '▶', '·',
];

/// Plugin text for hexe's chrome (a title, a label, help, a choice name,
/// a unit; `settings.md` §18.7): hidden characters become `·`, whitespace
/// collapses, box-drawing and block characters cannot draw a rule, a
/// leading run of mark glyphs is stripped, brackets cannot fake a button,
/// and the result is cut to `max` cells with `…`. Idempotent.
pub fn chrome(text: &str, max: u16) -> String {
    let plain: String = text
        .chars()
        .map(|c| match c {
            '\u{2500}'..='\u{259f}' => '·',
            c => c,
        })
        .collect();
    let cleaned = crate::tools::plugin_tab::text::clean_label(&plain, 256);
    let start = cleaned.trim_start_matches(|c: char| MARKS.contains(&c) || c == ' ' || c == '[');
    // The end too: what is left of a rule, or a button's closing bracket.
    let both = start.trim_end_matches([' ', '·', ']']);
    ellipsize(both, max)
}

/// A value as a row shows it: control and invisible characters escaped
/// (the user must see exactly what would be stored), never the chrome
/// rule.
pub fn escape(text: &str) -> String {
    crate::tools::settings::model::escape(text)
}

/// A float with as many decimals as its step needs (`0.05` shows two),
/// never an exponent.
pub fn float_text(v: f64, step: f64) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    let mut decimals = 0usize;
    let mut s = step.abs();
    while decimals < 6 && s.is_finite() && s > 0.0 && (s - s.round()).abs() > 1e-9 {
        s *= 10.0;
        decimals += 1;
    }
    format!("{v:.*}", decimals.max(1))
}

/// One item of a list, or a map's value, as text.
pub fn item_text(kind: &FieldKind, value: &FieldValue) -> String {
    match value {
        FieldValue::Text(s) | FieldValue::Path(s) | FieldValue::Choice(s) => s.clone(),
        FieldValue::Bool(b) => if *b { "on" } else { "off" }.to_owned(),
        FieldValue::Int(n) => n.to_string(),
        FieldValue::Float(f) => {
            let step = match kind {
                FieldKind::Float { step, .. } => *step,
                _ => 0.01,
            };
            float_text(*f, step)
        }
        FieldValue::Bytes { source, .. } => source.clone(),
        FieldValue::Toggle { value, .. } => value.clone(),
        _ => String::new(),
    }
}

/// How a row's value is to be coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The value (set: `text`; a default: `text_muted`).
    Value,
    /// Muted text (`unset`, a choice that is not the current one).
    Muted,
    /// An accent control (`‹`, `›`).
    Accent,
    /// The current choice's chip.
    Chip,
}

/// What a click on a part of the value does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// Flip the bool.
    Toggle,
    /// Take choice `n`.
    Pick(usize),
    /// The previous (`false`) or next choice.
    Step(bool),
}

/// One part of a value widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The text.
    pub text: String,
    /// Its colour role.
    pub tone: Tone,
    /// What a click on it does, if anything.
    pub click: Option<Click>,
}

fn piece(text: impl Into<String>, tone: Tone) -> Piece {
    Piece {
        text: text.into(),
        tone,
        click: None,
    }
}

/// `text` cut in the middle to `max` cells (both ends identify it).
pub fn middle_cut(text: &str, max: u16) -> String {
    if width(text) <= max || max < 5 {
        return ellipsize(text, max);
    }
    let half = usize::from(max.saturating_sub(1) / 2);
    let chars: Vec<char> = text.chars().collect();
    let head: String = chars.iter().take(half).collect();
    let tail_n = usize::from(max.saturating_sub(1)) - half;
    let tail: String = chars
        .iter()
        .skip(chars.len().saturating_sub(tail_n))
        .collect();
    format!("{head}…{tail}")
}

/// The preview of a list or a map (`3 items · a, b, c…`, `empty`).
pub fn collection_text(spec: &FieldSpec, value: &FieldValue, room: u16) -> String {
    let (n, one, many, names): (usize, &str, &str, Vec<String>) = match (&spec.kind, value) {
        (FieldKind::List { item, .. }, FieldValue::List(items)) => (
            items.len(),
            "item",
            "items",
            items.iter().map(|v| escape(&item_text(item, v))).collect(),
        ),
        (_, FieldValue::Map(entries)) => (
            entries.len(),
            "entry",
            "entries",
            entries.iter().map(|(k, _)| escape(k)).collect(),
        ),
        _ => (0, "item", "items", Vec::new()),
    };
    if n == 0 {
        return "empty".to_owned();
    }
    let head = format!("{n} {}", if n == 1 { one } else { many });
    let text = format!("{head} · {}", names.join(", "));
    if width(&text) <= room {
        text
    } else if width(&head) + 5 <= room {
        ellipsize(&text, room)
    } else {
        head
    }
}

/// A field's value as one line of text (a collapsed form row, a footer's
/// `Default <v>`): `on`/`off`, `30 s`, the choice's name, the escaped
/// text, `3 items · …`. An empty text is `unset`.
pub fn value_text(spec: &FieldSpec, value: &FieldValue, room: u16) -> String {
    match (&spec.kind, value) {
        (_, FieldValue::Bool(b)) => if *b { "on" } else { "off" }.to_owned(),
        (FieldKind::Int { unit, .. }, FieldValue::Int(n)) => {
            let unit = chrome(unit, 8);
            if unit.is_empty() {
                n.to_string()
            } else {
                format!("{n} {unit}")
            }
        }
        (FieldKind::Float { step, .. }, FieldValue::Float(f)) => float_text(*f, *step),
        (FieldKind::Choice { choices, .. }, FieldValue::Choice(v)) => choices
            .iter()
            .find(|c| c.value == *v)
            .map_or_else(|| escape(v), |c| choice_name(&c.label, &c.value)),
        (FieldKind::List { .. } | FieldKind::Map { .. }, v) => collection_text(spec, v, room),
        (kind, v) => {
            let text = item_text(kind, v);
            if text.is_empty() {
                "unset".to_owned()
            } else {
                middle_cut(&escape(&text), room)
            }
        }
    }
}

/// A choice as its chip reads: the label cleaned and cut to 24 cells, or
/// the stored value when the label cleans to nothing, escaped and with
/// its box-drawing characters as `·`, so a `──` choice never draws a rule
/// (QA-2711).
pub fn choice_name(label: &str, value: &str) -> String {
    let name = chrome(label, 24);
    if name.is_empty() {
        let plain: String = value
            .chars()
            .map(|c| match c {
                '\u{2500}'..='\u{259f}' => '·',
                c => c,
            })
            .collect();
        ellipsize(&escape(&plain), 24)
    } else {
        name
    }
}

/// The value widget of `spec` holding `value`, in `room` cells: a box and
/// a word for a bool, chips (or `‹ name ›` when they do not fit) for a
/// choice, text for the rest. Secrets are the caller's (it knows whether
/// one is set).
pub fn pieces(spec: &FieldSpec, value: &FieldValue, room: u16) -> Vec<Piece> {
    match (&spec.kind, value) {
        (FieldKind::Bool { .. }, FieldValue::Bool(b)) => vec![Piece {
            text: if *b { "[x] on" } else { "[ ] off" }.to_owned(),
            tone: Tone::Value,
            click: Some(Click::Toggle),
        }],
        (FieldKind::Choice { choices, .. }, FieldValue::Choice(now)) => {
            let names: Vec<String> = choices
                .iter()
                .map(|c| choice_name(&c.label, &c.value))
                .collect();
            let n = u16::try_from(names.len()).unwrap_or(u16::MAX);
            let chips_w = names.iter().map(|c| width(c)).sum::<u16>() + 2 * n.saturating_sub(1) + 2;
            let mut out = Vec::new();
            if chips_w <= room {
                for (i, (c, name)) in choices.iter().zip(&names).enumerate() {
                    let current = c.value == *now;
                    out.push(Piece {
                        text: if current {
                            format!("[{name}]")
                        } else {
                            name.clone()
                        },
                        tone: if current { Tone::Chip } else { Tone::Muted },
                        click: Some(Click::Pick(i)),
                    });
                    if i + 1 < choices.len() {
                        out.push(piece("  ", Tone::Muted));
                    }
                }
            } else {
                let name = choices
                    .iter()
                    .position(|c| c.value == *now)
                    .and_then(|i| names.get(i).cloned())
                    .unwrap_or_else(|| escape(now));
                out.push(Piece {
                    text: "‹ ".to_owned(),
                    tone: Tone::Accent,
                    click: Some(Click::Step(false)),
                });
                out.push(piece(ellipsize(&name, room.saturating_sub(4)), Tone::Value));
                out.push(Piece {
                    text: " ›".to_owned(),
                    tone: Tone::Accent,
                    click: Some(Click::Step(true)),
                });
            }
            out
        }
        (FieldKind::Text { hint, .. }, FieldValue::Text(v)) if v.is_empty() => {
            let hint = chrome(hint, 24);
            vec![piece(
                if hint.is_empty() {
                    "unset".to_owned()
                } else {
                    format!("unset · {hint}")
                },
                Tone::Muted,
            )]
        }
        (FieldKind::Path { .. }, FieldValue::Path(v)) if v.is_empty() => {
            vec![piece("unset", Tone::Muted)]
        }
        _ => vec![piece(value_text(spec, value, room), Tone::Value)],
    }
}

/// The right-edge hint, computed by hexe from numbers and kinds only
/// (never plugin text): `1–120`, `1 of 3`, `edit…`, `max 64`.
pub fn hint(spec: &FieldSpec, value: &FieldValue) -> Option<String> {
    match (&spec.kind, value) {
        (FieldKind::Int { min, max, .. }, _) => Some(format!("{min}–{max}")),
        (FieldKind::Float { min, max, step, .. }, _) => Some(format!(
            "{}–{}",
            float_text(*min, *step),
            float_text(*max, *step)
        )),
        (FieldKind::Choice { choices, .. }, FieldValue::Choice(now)) => choices
            .iter()
            .position(|c| c.value == *now)
            .map(|at| format!("{} of {}", at + 1, choices.len())),
        (FieldKind::List { .. } | FieldKind::Map { .. }, _) => Some("edit…".to_owned()),
        (FieldKind::Text { max, .. }, _) if *max < 4096 => Some(format!("max {max}")),
        _ => None,
    }
}

/// True for a kind edited as one line of text.
pub fn typed(kind: &FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::Text { .. }
            | FieldKind::Int { .. }
            | FieldKind::Float { .. }
            | FieldKind::Path { .. }
    )
}

/// True for a kind `←`/`→` step.
pub fn steppable(kind: &FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::Bool { .. }
            | FieldKind::Choice { .. }
            | FieldKind::Int { .. }
            | FieldKind::Float { .. }
    )
}

/// The text an input opens with for `value`.
pub fn input_text(kind: &FieldKind, value: &FieldValue) -> String {
    item_text(kind, value)
}

/// The TOML value typed text stands for under `kind`: a number when it
/// reads as one (else the text, so the validator names the type), the
/// text itself otherwise.
fn typed_toml(kind: &FieldKind, text: &str) -> toml::Value {
    let t = text.trim();
    match kind {
        FieldKind::Int { .. } => t
            .parse::<i64>()
            .map_or_else(|_| toml::Value::String(t.to_owned()), toml::Value::Integer),
        FieldKind::Float { .. } => t
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map_or_else(|| toml::Value::String(t.to_owned()), toml::Value::Float),
        FieldKind::Bool { .. } => match t {
            "true" | "on" => toml::Value::Boolean(true),
            "false" | "off" => toml::Value::Boolean(false),
            _ => toml::Value::String(t.to_owned()),
        },
        _ => toml::Value::String(text.to_owned()),
    }
}

/// Checks typed `text` against `spec` with the one validator: the value,
/// or hexe's message (it never carries the text).
pub fn parse_input(spec: &FieldSpec, text: &str) -> Result<FieldValue, String> {
    spec.parse(&typed_toml(&spec.kind, text))
        .map_err(|e| e.reason())
}

/// Checks typed `text` as one item of a list (or one value of a map)
/// whose items are `kind`.
pub fn parse_item(kind: &FieldKind, text: &str) -> Result<FieldValue, String> {
    let spec = FieldSpec {
        key: "item".to_owned(),
        label: String::new(),
        help: String::new(),
        secret: false,
        required: false,
        kind: kind.clone(),
    };
    parse_input(&spec, text)
}

/// Why `key` cannot be a map key, if it cannot (`settings.md` §18.4).
pub fn map_key_error(key: &str, taken: &[(String, FieldValue)]) -> Option<String> {
    let n = key.chars().count();
    if !(1..=hexe_core::field::MAX_ENTRY_KEY).contains(&n) || key.chars().any(char::is_control) {
        return Some("a key is 1-64 characters".to_owned());
    }
    taken
        .iter()
        .any(|(k, _)| k == key)
        .then(|| format!("{} already exists", ellipsize(&escape(key), 24)))
}

/// `value` after one `←`/`→` (`big`: ten steps; `wrap`: a choice wraps):
/// `None` when the kind has no step or the value would not change.
pub fn step(
    spec: &FieldSpec,
    value: &FieldValue,
    forward: bool,
    big: bool,
    wrap: bool,
) -> Option<FieldValue> {
    let next = match (&spec.kind, value) {
        (FieldKind::Bool { .. }, _) => FieldValue::Bool(forward),
        (FieldKind::Choice { choices, .. }, FieldValue::Choice(now)) => {
            let n = choices.len();
            if n == 0 {
                return None;
            }
            let at = choices.iter().position(|c| c.value == *now);
            let i = match (at, forward) {
                (None, true) => 0,
                (None, false) => n - 1,
                (Some(i), true) if i + 1 < n => i + 1,
                (Some(_), true) if wrap => 0,
                (Some(i), false) if i > 0 => i - 1,
                (Some(_), false) if wrap => n - 1,
                (Some(_), _) => return None,
            };
            FieldValue::Choice(choices.get(i)?.value.clone())
        }
        (FieldKind::Int { min, max, step, .. }, v) => {
            let n = v.as_int().unwrap_or(*min).clamp(*min, *max);
            let by = step.max(&1).saturating_mul(if big { 10 } else { 1 });
            let next = if forward {
                n.saturating_add(by)
            } else {
                n.saturating_sub(by)
            };
            FieldValue::Int(next.clamp(*min, *max))
        }
        (FieldKind::Float { min, max, step, .. }, v) => {
            let n = v.as_float().filter(|f| f.is_finite()).unwrap_or(*min);
            let by = if *step > 0.0 { *step } else { 0.1 } * if big { 10.0 } else { 1.0 };
            let next = if forward { n + by } else { n - by };
            // Rounded to the step's decimals so 0.1 + 0.2 reads 0.3.
            let text = float_text(next.clamp(*min, *max), *step);
            FieldValue::Float(text.parse::<f64>().unwrap_or(next).clamp(*min, *max))
        }
        _ => return None,
    };
    (next != *value).then_some(next)
}

/// `value` as a TOML value (what a config table holds): `None` for a
/// value a config table cannot hold (bytes, a toggle).
pub fn to_toml(value: &FieldValue) -> Option<toml::Value> {
    Some(match value {
        FieldValue::Text(s) | FieldValue::Path(s) | FieldValue::Choice(s) => {
            toml::Value::String(s.clone())
        }
        FieldValue::Bool(b) => toml::Value::Boolean(*b),
        FieldValue::Int(n) => toml::Value::Integer(*n),
        FieldValue::Float(f) => toml::Value::Float(*f),
        FieldValue::List(items) => {
            toml::Value::Array(items.iter().map(to_toml).collect::<Option<Vec<_>>>()?)
        }
        FieldValue::Map(entries) => {
            let mut t = toml::Table::new();
            for (k, v) in entries {
                t.insert(k.clone(), to_toml(v)?);
            }
            toml::Value::Table(t)
        }
        _ => return None,
    })
}

/// `value` as the raw TOML text a config writer puts after `key = `: a
/// list is an array, a map an inline table (in the map's own order), a
/// string a one-line basic string with hidden characters escaped.
pub fn toml_text(value: &FieldValue) -> Option<String> {
    Some(match value {
        FieldValue::Text(s) | FieldValue::Path(s) | FieldValue::Choice(s) => basic_string(s),
        FieldValue::Bool(b) => b.to_string(),
        FieldValue::Int(n) => n.to_string(),
        FieldValue::Float(f) => {
            if !f.is_finite() {
                return None;
            }
            let s = f.to_string();
            if s.contains(['.', 'e', 'E']) {
                s
            } else {
                format!("{s}.0")
            }
        }
        FieldValue::List(items) => {
            let parts = items.iter().map(toml_text).collect::<Option<Vec<_>>>()?;
            format!("[{}]", parts.join(", "))
        }
        FieldValue::Map(entries) => {
            if entries.is_empty() {
                return Some("{}".to_owned());
            }
            let parts = entries
                .iter()
                .map(|(k, v)| {
                    // A bare key where TOML allows one, else a quoted one.
                    let bare = !k.is_empty()
                        && k.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                    let key = if bare { k.clone() } else { basic_string(k) };
                    Some(format!("{key} = {}", toml_text(v)?))
                })
                .collect::<Option<Vec<_>>>()?;
            format!("{{ {} }}", parts.join(", "))
        }
        _ => return None,
    })
}

/// The entries of a map value (empty for anything else).
pub fn map_entries(value: &FieldValue) -> Vec<(String, FieldValue)> {
    match value {
        FieldValue::Map(entries) => entries.clone(),
        _ => Vec::new(),
    }
}

/// The number of rows of a list or a map, and its cap.
pub fn collection_len(spec: &FieldSpec, value: &FieldValue) -> (usize, usize) {
    match (&spec.kind, value) {
        (FieldKind::List { max_items, .. }, FieldValue::List(v)) => (v.len(), *max_items),
        (FieldKind::Map { max_entries, .. }, FieldValue::Map(v)) => (v.len(), *max_entries),
        (FieldKind::List { max_items, .. }, _) => (0, *max_items),
        (FieldKind::Map { max_entries, .. }, _) => (0, *max_entries),
        _ => (0, 0),
    }
}

/// The kind of a list's items or a map's values.
pub fn inner_kind(kind: &FieldKind) -> Option<&FieldKind> {
    match kind {
        FieldKind::List { item, .. } => Some(item),
        FieldKind::Map { value, .. } => Some(value),
        _ => None,
    }
}

// ---- Tab completion of a `Field(Path)` (rule 12) ---------------------------

/// What the last Tab completion of a path field says under it (L8, K4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionNote {
    /// Several names (directories end in `/`), and whether there were more.
    Names(Vec<String>, bool),
    /// Nothing starts with what was typed.
    NoMatch,
}

impl CompletionNote {
    /// The note a completion leaves: none for one name, the names for
    /// several, [`Self::NoMatch`] for none.
    pub fn of(c: &Completion) -> Option<Self> {
        match c.matches.len() {
            0 => Some(Self::NoMatch),
            1 if !c.more => None,
            _ => Some(Self::Names(c.matches.clone(), c.more)),
        }
    }

    /// The help line: `scan1.xml  scan2.xml  scans/  +3 more` (names
    /// escaped, as many as fit `width` cells), or `No file or folder
    /// starts with that`.
    pub fn line(&self, width: u16) -> String {
        let Self::Names(names, more) = self else {
            return "No file or folder starts with that".to_owned();
        };
        let width = usize::from(width);
        let plus = if *more { "+" } else { "" };
        let tail = |hidden: usize| match (hidden, *more) {
            (0, false) => String::new(),
            (0, true) => "  …".to_owned(),
            (n, _) => format!("  +{n}{plus} more · type to narrow"),
        };
        let mut shown: Vec<String> = Vec::new();
        let mut used = 0;
        for (i, n) in names.iter().enumerate() {
            let n = columns::clean(n);
            let add = columns::cells(&n) + if shown.is_empty() { 0 } else { 2 };
            let after = columns::cells(&tail(names.len() - i - 1));
            if !shown.is_empty() && used + add + after > width {
                break;
            }
            used += add;
            shown.push(n);
        }
        let hidden = names.len() - shown.len();
        format!("{}{}", shown.join("  "), tail(hidden))
    }
}

/// The Tab completion of one `Field(Path)` (rule 12): the request in
/// flight and what the last answer found, for the text it found it for.
/// The caller keeps one beside the field's [`LineInput`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathComplete {
    /// The completion in flight.
    pending: Option<RequestId>,
    /// What the last answer found and the field text it describes.
    found: Option<(String, CompletionNote)>,
    /// The field text the last answer left unchanged: a Tab on it would
    /// change nothing, so it moves on instead.
    settled: Option<String>,
}

impl PathComplete {
    /// Tab: asks for the completion of `text` through `ask` (the engine's
    /// completion, off the UI thread). False when there is nothing to ask
    /// (an empty field, no engine, or the last answer changed nothing for
    /// this very text: no match, or nothing more to add): Tab then does
    /// what it does in any other field.
    pub fn ask(&mut self, text: &str, ask: impl FnOnce(String) -> Option<RequestId>) -> bool {
        if text.is_empty() || self.settled.as_deref() == Some(text) {
            return false;
        }
        match ask(text.to_owned()) {
            Some(request) => {
                self.pending = Some(request);
                true
            }
            None => false,
        }
    }

    /// True while `request` is the completion this field waits for.
    pub fn waits_for(&self, request: RequestId) -> bool {
        self.pending == Some(request)
    }

    /// The answer to `request` (asked for `typed`): `line` takes the
    /// completed text when it still holds `typed` (typing since then
    /// wins). `None` when the answer is stale or not this field's;
    /// `Some(changed)` when it was taken.
    pub fn answer(
        &mut self,
        request: RequestId,
        typed: &str,
        c: &Completion,
        line: &mut LineInput,
    ) -> Option<bool> {
        if !self.waits_for(request) {
            return None;
        }
        self.pending = None;
        if line.text() != typed {
            return None;
        }
        let changed = c.text != typed;
        if changed {
            line.clear();
            line.insert(&c.text);
        }
        self.found = CompletionNote::of(c).map(|n| (line.text().to_owned(), n));
        self.settled = (!changed).then(|| line.text().to_owned());
        Some(changed)
    }

    /// [`Self::answer`] from the engine's notice; any other answer to the
    /// request (an error) just ends the wait.
    pub fn on_notice(
        &mut self,
        request: RequestId,
        result: &Result<AssetsReply, String>,
        line: &mut LineInput,
    ) -> Option<bool> {
        if !self.waits_for(request) {
            return None;
        }
        match result {
            Ok(AssetsReply::Completed { typed, completion }) => {
                self.answer(request, typed, completion, line)
            }
            _ => {
                self.pending = None;
                None
            }
        }
    }

    /// What the last answer found, while the field still holds `text`.
    pub fn note(&self, text: &str) -> Option<&CompletionNote> {
        self.found
            .as_ref()
            .filter(|(t, _)| t == text)
            .map(|(_, n)| n)
    }

    /// A pick of listed name `n`: the path's last component becomes it.
    /// False when nothing is listed for the field's text.
    pub fn pick(&mut self, n: usize, line: &mut LineInput) -> bool {
        let Some(CompletionNote::Names(names, _)) = self.note(line.text()) else {
            return false;
        };
        let Some(name) = names.get(n).cloned() else {
            return false;
        };
        let text = line.text();
        let head = text.rfind('/').map_or("", |i| text.get(..=i).unwrap_or(""));
        let picked = format!("{head}{name}");
        line.clear();
        line.insert(&picked);
        self.found = None;
        true
    }

    /// The field was edited: the note goes (an answer still on its way is
    /// dropped by [`Self::answer`], the text no longer matching).
    pub fn edited(&mut self) {
        self.found = None;
        self.settled = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::field::FieldChoice;

    fn spec(kind: FieldKind) -> FieldSpec {
        FieldSpec {
            key: "k".to_owned(),
            label: "K".to_owned(),
            help: String::new(),
            secret: false,
            required: false,
            kind,
        }
    }

    fn int() -> FieldSpec {
        spec(FieldKind::Int {
            min: 1,
            max: 120,
            step: 5,
            unit: "s".to_owned(),
            default: 10,
        })
    }

    #[test]
    fn plugin_text_cannot_draw_chrome() {
        assert_eq!(chrome("◇ ▸ Proxy", 24), "Proxy");
        assert_eq!(chrome("── Renderers ──", 24), "Renderers");
        assert_eq!(chrome("a\nb\u{202e}c", 24), "a b·c");
        assert_eq!(chrome("[ Reset ]", 24), "Reset");
        assert_eq!(chrome("! warn", 24), "warn");
        assert_eq!(chrome("█▓ x", 24), "x");
        // Idempotent, and cut with an ellipsis.
        let once = chrome("~ a very long label indeed", 10);
        assert_eq!(chrome(&once, 10), once);
        assert!(once.ends_with('…'));
    }

    #[test]
    fn values_read_by_kind() {
        assert_eq!(value_text(&int(), &FieldValue::Int(30), 40), "30 s");
        let f = spec(FieldKind::Float {
            min: 0.0,
            max: 1.0,
            step: 0.05,
            default: 0.35,
        });
        assert_eq!(value_text(&f, &FieldValue::Float(0.35), 40), "0.35");
        assert_eq!(
            hint(&f, &FieldValue::Float(0.35)).as_deref(),
            Some("0.00–1.00")
        );
        let list = spec(FieldKind::List {
            item: Box::new(FieldKind::Text {
                max: 64,
                default: String::new(),
                hint: String::new(),
            }),
            max_items: 64,
        });
        let v = FieldValue::List(vec![
            FieldValue::Text("a".into()),
            FieldValue::Text("b\u{1b}".into()),
        ]);
        assert_eq!(value_text(&list, &v, 40), "2 items · a, b\\x1b");
        assert_eq!(
            value_text(&list, &FieldValue::List(Vec::new()), 40),
            "empty"
        );
        assert_eq!(hint(&list, &v).as_deref(), Some("edit…"));
        assert_eq!(hint(&int(), &FieldValue::Int(1)).as_deref(), Some("1–120"));
    }

    #[test]
    fn typed_text_is_checked_by_the_one_validator() {
        assert_eq!(parse_input(&int(), " 30 "), Ok(FieldValue::Int(30)));
        // The same reason the file's value gets.
        let from_file = int()
            .parse(&toml::Value::Integer(500))
            .map_err(|e| e.reason());
        assert_eq!(parse_input(&int(), "500"), from_file);
        let typed = parse_input(&int(), "three").unwrap_err();
        let filed = int()
            .parse(&toml::Value::String("three".into()))
            .unwrap_err()
            .reason();
        assert_eq!(typed, filed);
        assert!(!typed.contains("three"));
    }

    #[test]
    fn steps_stay_in_range_and_choices_wrap_on_request() {
        assert_eq!(
            step(&int(), &FieldValue::Int(118), true, false, false),
            Some(FieldValue::Int(120))
        );
        assert_eq!(
            step(&int(), &FieldValue::Int(120), true, false, false),
            None
        );
        assert_eq!(
            step(&int(), &FieldValue::Int(60), false, true, false),
            Some(FieldValue::Int(10))
        );
        let c = spec(FieldKind::Choice {
            choices: ["fast", "slow"]
                .iter()
                .map(|v| FieldChoice {
                    value: (*v).to_owned(),
                    label: (*v).to_owned(),
                })
                .collect(),
            default: "fast".to_owned(),
        });
        let slow = FieldValue::Choice("slow".into());
        assert_eq!(step(&c, &slow, true, false, false), None);
        assert_eq!(
            step(&c, &slow, true, false, true),
            Some(FieldValue::Choice("fast".into()))
        );
    }

    #[test]
    fn values_are_written_as_toml_the_validator_reads_back() {
        let v = FieldValue::List(vec![
            FieldValue::Text("a \"b\"".into()),
            FieldValue::Text("c\u{202e}".into()),
        ]);
        let text = toml_text(&v).unwrap();
        assert_eq!(text, "[\"a \\\"b\\\"\", \"c\\u202E\"]");
        let back: toml::Table = toml::from_str(&format!("k = {text}")).unwrap();
        assert_eq!(back.get("k"), to_toml(&v).as_ref());
        let m = FieldValue::Map(vec![
            ("b key".into(), FieldValue::Int(2)),
            ("a".into(), FieldValue::Bool(true)),
        ]);
        let text = toml_text(&m).unwrap();
        assert_eq!(text, r#"{ "b key" = 2, a = true }"#);
        assert!(toml::from_str::<toml::Table>(&format!("k = {text}")).is_ok());
        assert_eq!(toml_text(&FieldValue::Float(2.0)).as_deref(), Some("2.0"));
        assert_eq!(
            toml_text(&FieldValue::Map(Vec::new())).as_deref(),
            Some("{}")
        );
    }

    fn odd_text() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        prop_oneof![
            Just(String::new()),
            Just("a.b".to_owned()),
            Just("\"q\"".to_owned()),
            Just("x\\y".to_owned()),
            Just("é ✓ 日本".to_owned()),
            Just("c\u{202e}\u{200b}".to_owned()),
            "\\PC{0,24}",
            any::<String>().prop_map(|s| s.chars().take(24).collect()),
        ]
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// QA (PC2 review, Q9): a list or a map with odd keys and texts
        /// (quotes, dots, backslashes, unicode, hidden characters, empty)
        /// is written as TOML that reads back as the same value.
        #[test]
        fn toml_text_reads_back_the_same(
            items in proptest::collection::vec(odd_text(), 0..6),
            entries in proptest::collection::vec((odd_text(), odd_text()), 0..6),
            n in proptest::prelude::any::<i64>(),
        ) {
            let list = FieldValue::List(items.into_iter().map(FieldValue::Text).collect());
            let mut seen = std::collections::BTreeSet::new();
            let map = FieldValue::Map(
                entries
                    .into_iter()
                    .filter(|(k, _)| seen.insert(k.clone()))
                    .enumerate()
                    .map(|(i, (k, v))| {
                        let v = if i % 2 == 0 { FieldValue::Text(v) } else { FieldValue::Int(n) };
                        (k, v)
                    })
                    .collect(),
            );
            for v in [list, map] {
                let text = toml_text(&v).expect("text, numbers and maps have a TOML text");
                let back: toml::Table = toml::from_str(&format!("k = {text}"))
                    .map_err(|e| proptest::test_runner::TestCaseError::fail(format!("{text}: {e}")))?;
                let want = to_toml(&v);
                proptest::prop_assert_eq!(back.get("k"), want.as_ref(), "{}", text);
            }
        }
    }

    #[test]
    fn map_keys_are_checked() {
        let taken = vec![("team".to_owned(), FieldValue::Int(1))];
        assert_eq!(
            map_key_error("team", &taken).as_deref(),
            Some("team already exists")
        );
        assert_eq!(
            map_key_error("", &taken).as_deref(),
            Some("a key is 1-64 characters")
        );
        assert_eq!(map_key_error("env", &taken), None);
    }

    /// Rule 12: the path field's Tab completion asks off the UI thread,
    /// takes its answer, drops a stale one, and a Tab that would change
    /// nothing moves on.
    #[test]
    fn path_completion_asks_takes_and_drops() {
        let mut c = PathComplete::default();
        let mut line = LineInput::new("~/sc");
        // Nothing to ask for an empty field or without an engine.
        assert!(!c.ask("", |_| Some(1)));
        assert!(!c.ask("~/sc", |_| None));
        assert!(c.ask("~/sc", |t| {
            assert_eq!(t, "~/sc");
            Some(7)
        }));
        assert!(c.waits_for(7));
        // Another request's answer is not this field's.
        let names = Completion {
            text: "~/scan".into(),
            matches: vec!["scan1.xml".into(), "scans/".into()],
            more: false,
        };
        assert_eq!(c.answer(8, "~/sc", &names, &mut line), None);
        assert_eq!(c.answer(7, "~/sc", &names, &mut line), Some(true));
        assert_eq!(line.text(), "~/scan");
        assert_eq!(
            c.note("~/scan"),
            Some(&CompletionNote::Names(
                vec!["scan1.xml".into(), "scans/".into()],
                false
            ))
        );
        // A pick takes a listed name.
        assert!(c.pick(1, &mut line));
        assert_eq!(line.text(), "~/scans/");
        // Typing since the Tab wins: the late answer is dropped.
        assert!(c.ask("~/scans/", |_| Some(9)));
        line.insert("x");
        let one = Completion {
            text: "~/scans/a.xml".into(),
            matches: vec!["a.xml".into()],
            more: false,
        };
        assert_eq!(c.answer(9, "~/scans/", &one, &mut line), None);
        assert_eq!(line.text(), "~/scans/x");
        assert!(!c.waits_for(9));
        // No match: said once, the next Tab moves on.
        assert!(c.ask("~/scans/x", |_| Some(10)));
        let none = Completion {
            text: "~/scans/x".into(),
            ..Completion::default()
        };
        assert_eq!(c.answer(10, "~/scans/x", &none, &mut line), Some(false));
        assert_eq!(c.note("~/scans/x"), Some(&CompletionNote::NoMatch));
        assert!(!c.ask("~/scans/x", |_| Some(11)));
        // An edit forgets it.
        c.edited();
        assert!(c.note("~/scans/x").is_none());
        assert!(c.ask("~/scans/x", |_| Some(12)));
        // An error answer ends the wait.
        assert_eq!(c.on_notice(12, &Err("gone".into()), &mut line), None);
        assert!(!c.waits_for(12));
    }
}
