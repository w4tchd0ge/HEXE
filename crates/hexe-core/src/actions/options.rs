//! Typed options of an action (playtest G2, `[[actions.options]]`): the
//! fields of the typed "Edit command" dialog, declared as data inside the
//! action definition.
//!
//! The engine does not change: an edit is still an argument template
//! that passes [`ActionDef::with_args`](super::ActionDef::with_args) and
//! the edit rules. Options are a layer on top. Each one names how a value
//! becomes argv (a flag, a flag and its value, an `args` shape with
//! `{value}`, or one of an enum's argument lists), and the loader checks
//! that the options' defaults are exactly what the action's `args`
//! already contain, together and in the declared order:
//!
//! ```text
//! args = -u {origin}{path}FUZZ -w {wordlist} | -ac -t 40 -rate 100 | -of json -o {output_file} -noninteractive
//!        prefix (fixed)                   the defaults' span    suffix (fixed)
//! ```
//!
//! [`OptionSet::assemble`] builds a command from values: the prefix, each
//! option's argv in declared order, the raw arguments, the suffix. With
//! the defaults and no raw arguments it is the action's own `args`.
//! [`OptionSet::read_back`] maps an argument list (a remembered edit, a
//! hand-edited raw field) back to values; what no option claims stays in
//! the raw arguments, verbatim. A list it cannot represent (the fixed part
//! changed) gives `None` and the dialog falls back to the list editor.
//!
//! A typed value is literal: its braces are doubled (`{{`) before it
//! enters the template, so a value can never name a placeholder. Values
//! are bounded and checked by kind ([`OptionDef::check`]); the whole
//! command is then checked by the edit rules as any edit is.

use std::fmt;

/// Most options per action.
pub const MAX_OPTIONS: usize = 32;
/// Most values of an `enum` option.
pub const MAX_VALUES: usize = 24;
/// Most argv elements one option value renders.
pub const MAX_FRAGMENT: usize = 8;
/// Longest typed value (characters).
pub const MAX_VALUE: usize = 256;
/// Longest option label (characters).
pub const MAX_OPTION_LABEL: usize = 32;
/// Longest group name (characters).
pub const MAX_GROUP: usize = 24;
/// Longest help line or placeholder (characters).
pub const MAX_HELP: usize = 120;
/// Widest a field's box may ask to be (cells).
pub const MAX_WIDTH: u16 = 60;
/// The group of an option that names none.
pub const DEFAULT_GROUP: &str = "Options";

/// What one item of a `list` (or a `text` value) must look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    /// A whole number `0`-`999999999`.
    Int,
    /// A whole number or a range `a-b` (`a` ≤ `b`).
    Range,
    /// An HTTP status `100`-`599`, a range of them, or `all`.
    Status,
    /// A file extension with its dot (`.php`).
    Ext,
    /// A word without spaces, quotes or control characters.
    Word,
    /// Seconds, decimal (`0.5`), or a range of them (`0.1-2`).
    Seconds,
    /// A time with an optional unit (`30m`, `90s`, `500ms`, `1h`).
    Time,
}

impl ItemKind {
    /// Every kind, as the TOML names them.
    pub const ALL: [ItemKind; 7] = [
        Self::Int,
        Self::Range,
        Self::Status,
        Self::Ext,
        Self::Word,
        Self::Seconds,
        Self::Time,
    ];

    /// Name as written in TOML.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Int => "int",
            Self::Range => "range",
            Self::Status => "status",
            Self::Ext => "ext",
            Self::Word => "word",
            Self::Seconds => "seconds",
            Self::Time => "time",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// A valid value, for the loader's checks.
    fn sample(self) -> &'static str {
        match self {
            Self::Int | Self::Range | Self::Seconds => "1",
            Self::Status => "200",
            Self::Ext => ".x",
            Self::Word => "x",
            Self::Time => "1s",
        }
    }

    /// Why `s` is not one item of this kind.
    pub fn check(self, s: &str) -> Result<(), String> {
        let shown = preview(s);
        let int = |t: &str| -> Option<u64> {
            (!t.is_empty() && t.len() <= 9 && t.bytes().all(|b| b.is_ascii_digit()))
                .then(|| t.parse().ok())
                .flatten()
        };
        let decimal = |t: &str| -> Option<f64> {
            let (a, b) = t.split_once('.').unwrap_or((t, "0"));
            (!a.is_empty()
                && a.len() <= 6
                && !b.is_empty()
                && b.len() <= 3
                && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()))
            .then(|| t.parse().ok())
            .flatten()
        };
        match self {
            Self::Int => int(s)
                .map(|_| ())
                .ok_or_else(|| format!("\"{shown}\" is not a whole number")),
            Self::Range => {
                let ok = match s.split_once('-') {
                    Some((a, b)) => int(a).zip(int(b)).is_some_and(|(a, b)| a <= b),
                    None => int(s).is_some(),
                };
                ok.then_some(())
                    .ok_or_else(|| format!("\"{shown}\" is not a number or a range a-b"))
            }
            Self::Status => {
                let code = |t: &str| int(t).filter(|n| (100..=599).contains(n));
                let ok = s == "all"
                    || match s.split_once('-') {
                        Some((a, b)) => code(a).zip(code(b)).is_some_and(|(a, b)| a <= b),
                        None => code(s).is_some(),
                    };
                ok.then_some(()).ok_or_else(|| {
                    format!("\"{shown}\" is not a status code (100-599, a range a-b, or all)")
                })
            }
            Self::Ext => {
                let ok = s.strip_prefix('.').is_some_and(|rest| {
                    !rest.is_empty()
                        && rest.len() <= 16
                        && rest
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'~'))
                });
                if ok {
                    Ok(())
                } else if !s.starts_with('.') && !s.is_empty() {
                    Err(format!("\"{shown}\" needs its dot (.{shown})"))
                } else {
                    Err(format!("\"{shown}\" is not a file extension (.php)"))
                }
            }
            Self::Word => {
                let ok = !s.is_empty()
                    && s.chars().count() <= 64
                    && s.chars().all(|c| {
                        !c.is_control() && !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\')
                    });
                ok.then_some(())
                    .ok_or_else(|| format!("\"{shown}\" is not one word"))
            }
            Self::Seconds => {
                let ok = match s.split_once('-') {
                    Some((a, b)) => decimal(a).zip(decimal(b)).is_some_and(|(a, b)| a <= b),
                    None => decimal(s).is_some(),
                };
                ok.then_some(()).ok_or_else(|| {
                    format!("\"{shown}\" is not a number of seconds (0.5, or a range 0.1-2)")
                })
            }
            Self::Time => {
                let digits = s.bytes().take_while(u8::is_ascii_digit).count();
                let (n, unit) = s.split_at(digits);
                let ok = int(n).is_some() && matches!(unit, "" | "ms" | "s" | "m" | "h");
                ok.then_some(())
                    .ok_or_else(|| format!("\"{shown}\" is not a time (30m, 90s, 500ms, 1h)"))
            }
        }
    }
}

/// A short, printable form of a typed value for a message.
fn preview(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(24)
        .collect();
    if s.chars().count() > 24 {
        format!("{clean}…")
    } else {
        clean
    }
}

/// One choice of an `enum` option: its label and the argv it adds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnumValue {
    /// What the field shows (`T3 normal`).
    pub label: String,
    /// The argument template it adds (empty: nothing).
    pub args: Vec<String>,
}

/// What kind of value an option takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OptionKind {
    /// On or off: one flag present or absent.
    Bool,
    /// A whole number within `min..=max`; empty leaves the flag out.
    Int {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
    },
    /// One of a list of argv choices.
    Enum(Vec<EnumValue>),
    /// Items joined by `sep`, each checked as `item`; empty leaves it out.
    List {
        /// The separator.
        sep: char,
        /// What each item is.
        item: ItemKind,
    },
    /// A choice from a named registry (`source = "wordlists"`): the
    /// `{wordlist}` the run uses. Adds no argv of its own.
    Path,
    /// Free text (one argv element), optionally checked as `item`.
    Text {
        /// What the text must be.
        item: Option<ItemKind>,
    },
}

impl OptionKind {
    /// Name as written in TOML.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int { .. } => "int",
            Self::Enum(_) => "enum",
            Self::List { .. } => "list",
            Self::Path => "path",
            Self::Text { .. } => "text",
        }
    }

    /// Whether the value is typed text (int, list, text).
    pub fn is_typed(&self) -> bool {
        matches!(
            self,
            Self::Int { .. } | Self::List { .. } | Self::Text { .. }
        )
    }
}

/// How a value becomes argv.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Shape {
    /// A bool's flag: present when the value is `when_on`.
    Switch {
        /// The flag.
        flag: String,
        /// `true` for `flag`, `false` for `off_flag`.
        when_on: bool,
    },
    /// `flag value` (two elements).
    Flag(String),
    /// Elements with `{value}` in them.
    Args(Vec<String>),
    /// Nothing (enum: its values carry the argv; path).
    None,
}

/// An option's value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OptionValue {
    /// A bool.
    Bool(bool),
    /// An enum's value, by index.
    Choice(usize),
    /// Typed text (int, list, text) or a registry name (path). Empty
    /// leaves the option out.
    Text(String),
}

impl fmt::Display for OptionValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{}", if *b { "on" } else { "off" }),
            Self::Choice(i) => write!(f, "#{i}"),
            Self::Text(t) => f.write_str(t),
        }
    }
}

/// One `[[actions.options]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OptionDef {
    /// Stable key (`threads`).
    pub id: String,
    /// The field's label (`Threads`).
    pub label: String,
    /// The group it is drawn in (`Speed`).
    pub group: String,
    /// One line of help.
    pub help: Option<String>,
    /// What the empty box shows (`ffuf's default`).
    pub placeholder: Option<String>,
    /// Cells the value box asks for (packing hint).
    pub width: u16,
    /// Its kind.
    pub kind: OptionKind,
    /// How a value becomes argv.
    pub shape: Shape,
    /// The value `args` already contain.
    pub default: OptionValue,
}

/// Doubles the braces of a typed value, so the template reads it as text.
pub fn escape_braces(s: &str) -> String {
    s.replace('{', "{{").replace('}', "}}")
}

/// The inverse of [`escape_braces`]; `None` when `s` holds a placeholder
/// or a lone brace (not a typed value).
pub fn unescape_braces(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {
                if chars.peek() == Some(&c) {
                    chars.next();
                    out.push(c);
                } else {
                    return None;
                }
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

const VALUE: &str = "{value}";

impl OptionDef {
    /// Why `value` cannot be this option's (the message names no field).
    pub fn check(&self, value: &OptionValue) -> Result<(), String> {
        match (&self.kind, value) {
            (OptionKind::Bool, OptionValue::Bool(_)) => Ok(()),
            (OptionKind::Enum(values), OptionValue::Choice(i)) if *i < values.len() => Ok(()),
            (OptionKind::Path, OptionValue::Text(_)) => Ok(()),
            (kind, OptionValue::Text(t)) if kind.is_typed() => {
                if t.is_empty() {
                    return Ok(());
                }
                if t.chars().count() > MAX_VALUE {
                    return Err(format!("at most {MAX_VALUE} characters"));
                }
                if t.chars().any(char::is_control) {
                    return Err("no control characters".into());
                }
                match kind {
                    OptionKind::Int { min, max } => {
                        let n = (t.len() <= 19
                            && t.bytes().enumerate().all(|(i, b)| {
                                b.is_ascii_digit() || (i == 0 && b == b'-' && t.len() > 1)
                            }))
                        .then(|| t.parse::<i64>().ok())
                        .flatten()
                        .ok_or_else(|| format!("\"{}\" is not a whole number", preview(t)))?;
                        if n < *min || n > *max {
                            return Err(format!("must be {min}-{max}"));
                        }
                        Ok(())
                    }
                    OptionKind::List { sep, item } => {
                        for part in t.split(*sep) {
                            if part.is_empty() {
                                return Err(format!("an empty item between two \"{sep}\""));
                            }
                            item.check(part)?;
                        }
                        Ok(())
                    }
                    OptionKind::Text { item: Some(item) } => item.check(t),
                    _ => Ok(()),
                }
            }
            _ => Err("not a value of this option".into()),
        }
    }

    /// The argument template `value` adds (typed text with its braces
    /// doubled, so it stays literal).
    pub fn fragment(&self, value: &OptionValue) -> Vec<String> {
        match (&self.kind, value, &self.shape) {
            (_, OptionValue::Bool(b), Shape::Switch { flag, when_on }) => {
                if b == when_on {
                    vec![flag.clone()]
                } else {
                    Vec::new()
                }
            }
            (OptionKind::Enum(values), OptionValue::Choice(i), _) => {
                values.get(*i).map(|v| v.args.clone()).unwrap_or_default()
            }
            (OptionKind::Path, _, _) => Vec::new(),
            (_, OptionValue::Text(t), _) if t.is_empty() => Vec::new(),
            (_, OptionValue::Text(t), Shape::Flag(flag)) => vec![flag.clone(), escape_braces(t)],
            (_, OptionValue::Text(t), Shape::Args(shape)) => {
                let v = escape_braces(t);
                shape.iter().map(|e| e.replace(VALUE, &v)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The value when nothing of this option is in a command: a bool's
    /// other state, an enum's empty choice, empty text. `None` for an
    /// enum without an empty choice.
    fn absent(&self) -> Option<OptionValue> {
        match (&self.kind, &self.shape) {
            (OptionKind::Bool, Shape::Switch { when_on, .. }) => Some(OptionValue::Bool(!when_on)),
            (OptionKind::Enum(values), _) => values
                .iter()
                .position(|v| v.args.is_empty())
                .map(OptionValue::Choice),
            (OptionKind::Path, _) => Some(self.default.clone()),
            _ => Some(OptionValue::Text(String::new())),
        }
    }

    /// The value this option reads at `args[at..]`, and how many elements
    /// it takes, if it reads one there.
    fn read_at(&self, args: &[String], at: usize) -> Option<(OptionValue, usize)> {
        let rest = args.get(at..)?;
        match (&self.kind, &self.shape) {
            (OptionKind::Bool, Shape::Switch { flag, when_on }) => {
                (rest.first() == Some(flag)).then_some((OptionValue::Bool(*when_on), 1))
            }
            (OptionKind::Enum(values), _) => values
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.args.is_empty() && rest.starts_with(&v.args))
                .max_by_key(|(_, v)| v.args.len())
                .map(|(i, v)| (OptionValue::Choice(i), v.args.len())),
            (_, Shape::Flag(flag)) if self.kind.is_typed() => {
                if rest.first() != Some(flag) {
                    return None;
                }
                let v = unescape_braces(rest.get(1)?)?;
                Some((OptionValue::Text(v), 2))
            }
            (_, Shape::Args(shape)) if self.kind.is_typed() => {
                let mut value: Option<String> = None;
                for (e, a) in shape.iter().zip(rest) {
                    match e.split_once(VALUE) {
                        Some((pre, post)) => {
                            let mid = a
                                .strip_prefix(pre)
                                .and_then(|m| m.strip_suffix(post))
                                .filter(|_| a.len() >= pre.len() + post.len())?;
                            let v = unescape_braces(mid)?;
                            if v.is_empty() || value.as_ref().is_some_and(|w| *w != v) {
                                return None;
                            }
                            value = Some(v);
                        }
                        None if e == a => {}
                        None => return None,
                    }
                }
                if rest.len() < shape.len() {
                    return None;
                }
                Some((OptionValue::Text(value?), shape.len()))
            }
            _ => None,
        }
    }
}

/// Where an assembled argument came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The action's fixed part.
    Fixed,
    /// Option `n` (index into [`OptionSet::options`]).
    Option(usize),
    /// Raw argument `n`.
    Raw(usize),
}

/// An assembled argument template and where each element came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assembly {
    /// The template, one string per argv element.
    pub args: Vec<String>,
    /// Per element, its source.
    pub sources: Vec<Source>,
}

/// An action's options, with the span of `args` their defaults fill.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct OptionSet {
    /// The options, in declared order.
    pub options: Vec<OptionDef>,
    /// The fixed elements before the options.
    prefix: Vec<String>,
    /// The fixed elements after the options (and the raw arguments).
    suffix: Vec<String>,
}

/// What [`OptionSet::read_back`] found in a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBack {
    /// One value per option.
    pub values: Vec<OptionValue>,
    /// What no option claimed, verbatim, in order.
    pub raw: Vec<String>,
}

impl OptionSet {
    /// Whether the action declares none.
    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
    }

    /// The defaults, one per option.
    pub fn defaults(&self) -> Vec<OptionValue> {
        self.options.iter().map(|o| o.default.clone()).collect()
    }

    /// Every argument an `enum` choice adds (the profiles the definition
    /// vouches for, PT-G2.3), in declared order.
    pub fn enum_args(&self) -> Vec<String> {
        self.options
            .iter()
            .flat_map(|o| match &o.kind {
                OptionKind::Enum(values) => values.iter().flat_map(|v| v.args.clone()).collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// The groups in the order their first option is declared.
    pub fn groups(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for o in &self.options {
            if !out.contains(&o.group.as_str()) {
                out.push(&o.group);
            }
        }
        out
    }

    /// The template of `values` (one per option; a missing one is its
    /// default) and `raw`: prefix, options in declared order, raw, suffix.
    pub fn assemble(&self, values: &[OptionValue], raw: &[String]) -> Assembly {
        let mut args: Vec<String> = Vec::new();
        let mut sources: Vec<Source> = Vec::new();
        for a in &self.prefix {
            args.push(a.clone());
            sources.push(Source::Fixed);
        }
        for (i, o) in self.options.iter().enumerate() {
            let v = values.get(i).unwrap_or(&o.default);
            for a in o.fragment(v) {
                args.push(a);
                sources.push(Source::Option(i));
            }
        }
        for (i, a) in raw.iter().enumerate() {
            args.push(a.clone());
            sources.push(Source::Raw(i));
        }
        for a in &self.suffix {
            args.push(a.clone());
            sources.push(Source::Fixed);
        }
        Assembly { args, sources }
    }

    /// The options `words` spell (each option claims its first match,
    /// scanning left to right) and the words none claims, in order.
    pub fn claim(&self, words: &[String]) -> (Vec<Option<OptionValue>>, Vec<String>) {
        let mut values: Vec<Option<OptionValue>> = vec![None; self.options.len()];
        let mut raw: Vec<String> = Vec::new();
        let mut i = 0;
        while i < words.len() {
            let hit = self.options.iter().enumerate().find_map(|(k, o)| {
                if values.get(k).is_some_and(Option::is_some) {
                    return None;
                }
                o.read_at(words, i).map(|(v, n)| (k, v, n))
            });
            match hit {
                Some((k, v, n)) => {
                    if let Some(slot) = values.get_mut(k) {
                        *slot = Some(v);
                    }
                    i += n.max(1);
                }
                None => {
                    if let Some(a) = words.get(i) {
                        raw.push(a.clone());
                    }
                    i += 1;
                }
            }
        }
        (values, raw)
    }

    /// Maps `args` (a template, one string per element) back to option
    /// values and raw arguments. `None` when the fixed part of the action
    /// is not in it, or an enum without an empty choice is missing.
    pub fn read_back(&self, args: &[String]) -> Option<ReadBack> {
        let fixed = self.prefix.len() + self.suffix.len();
        let middle: Vec<String> = if args.len() >= fixed
            && args.starts_with(&self.prefix)
            && args.ends_with(&self.suffix)
        {
            args.get(self.prefix.len()..args.len() - self.suffix.len())?
                .to_vec()
        } else {
            // A hand edit moved things: take the fixed elements out in
            // order, if they are all there.
            let mut skeleton = self.prefix.iter().chain(&self.suffix).peekable();
            let mut rest = Vec::new();
            for a in args {
                if skeleton.peek() == Some(&a) {
                    skeleton.next();
                } else {
                    rest.push(a.clone());
                }
            }
            if skeleton.peek().is_some() {
                return None;
            }
            rest
        };
        let (values, raw) = self.claim(&middle);
        let values: Vec<OptionValue> = self
            .options
            .iter()
            .zip(values)
            .map(|(o, v)| v.or_else(|| o.absent()))
            .collect::<Option<_>>()?;
        // The same elements must come out again (in the options' order).
        let mut again = self.assemble(&values, &raw).args;
        let mut given = args.to_vec();
        again.sort();
        given.sort();
        (again == given).then_some(ReadBack { values, raw })
    }
}

/// An option's TOML entry, before checks.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawOption {
    id: toml::Spanned<String>,
    label: toml::Spanned<String>,
    kind: toml::Spanned<String>,
    #[serde(default)]
    group: Option<toml::Spanned<String>>,
    #[serde(default)]
    help: Option<toml::Spanned<String>>,
    #[serde(default)]
    placeholder: Option<toml::Spanned<String>>,
    #[serde(default)]
    width: Option<toml::Spanned<i64>>,
    #[serde(default)]
    flag: Option<toml::Spanned<String>>,
    #[serde(default)]
    off_flag: Option<toml::Spanned<String>>,
    #[serde(default)]
    args: Option<toml::Spanned<Vec<String>>>,
    #[serde(default)]
    default: Option<toml::Spanned<toml::Value>>,
    #[serde(default)]
    min: Option<toml::Spanned<i64>>,
    #[serde(default)]
    max: Option<toml::Spanned<i64>>,
    #[serde(default)]
    values: Option<toml::Spanned<Vec<RawEnumValue>>>,
    #[serde(default)]
    sep: Option<toml::Spanned<String>>,
    #[serde(default)]
    item: Option<toml::Spanned<String>>,
    #[serde(default)]
    source: Option<toml::Spanned<String>>,
}

/// An enum choice's TOML entry.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawEnumValue {
    label: String,
    #[serde(default)]
    args: Vec<String>,
}

/// An option error: the byte span it is about and why.
pub(super) type OptionError = (std::ops::Range<usize>, String);

/// A flag: `-x`/`--x`, at most 64 bytes, no spaces, braces, `=` or
/// control characters.
fn valid_flag(s: &str) -> bool {
    let body = s.trim_start_matches('-');
    s.starts_with('-')
        && !body.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| {
            !c.is_control() && !c.is_whitespace() && !matches!(c, '{' | '}' | '=' | '"' | '\'')
        })
}

/// A label, group or help text: 1-`max` characters, no control ones.
fn valid_text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
}

/// Checks one argument template element (with `{value}` filled with a
/// sample): it must parse as an element.
fn valid_element(s: &str) -> Result<(), String> {
    super::template::Element::parse(s)
        .map(|_| ())
        .map_err(|e| e.message)
}

/// Converts and checks the raw options of an action whose argument
/// template is `args` (`tool`'s edit rules apply), with its wordlist name
/// and its `options_before` element (and that key's span), if it names one.
pub(super) fn convert_options(
    raw: Vec<RawOption>,
    span: std::ops::Range<usize>,
    tool: &str,
    args: &[String],
    wordlist: Option<&str>,
    before: Option<(&str, std::ops::Range<usize>)>,
) -> Result<OptionSet, OptionError> {
    convert_options_with(raw, span, tool, args, wordlist, before, false)
}

/// [`convert_options`]; with `trusted_enums` an `enum`'s choices are not
/// judged by the edit rules: they are profiles HEXE ships (PT-G2.3, the
/// built-in tool forms' `Scripts`), a trusted definition (proposal §5).
pub(super) fn convert_options_with(
    raw: Vec<RawOption>,
    span: std::ops::Range<usize>,
    tool: &str,
    args: &[String],
    wordlist: Option<&str>,
    before: Option<(&str, std::ops::Range<usize>)>,
    trusted_enums: bool,
) -> Result<OptionSet, OptionError> {
    if raw.len() > MAX_OPTIONS {
        return Err((span, format!("at most {MAX_OPTIONS} options per action")));
    }
    let mut options: Vec<OptionDef> = Vec::with_capacity(raw.len());
    let mut paths = 0;
    for r in raw {
        let o = convert_option(r, tool, args, wordlist, trusted_enums)?;
        if options.iter().any(|p| p.id == o.id) {
            return Err((span, format!("duplicate option id `{}`", o.id)));
        }
        if o.kind == OptionKind::Path {
            paths += 1;
            if paths > 1 {
                return Err((span, "at most one path option per action".into()));
            }
        }
        options.push(o);
    }
    // The defaults must be exactly what `args` hold, together and in the
    // declared order, so the dialog and the action's command agree.
    let defaults: Vec<String> = options
        .iter()
        .flat_map(|o| o.fragment(&o.default))
        .collect();
    let at = match &before {
        // PT-G2.2: options (and raw arguments) go before this fixed
        // element (sslscan reads its target only as its last argument), so
        // the defaults must end right before it.
        Some((element, before_span)) => {
            let mut hits = args
                .iter()
                .enumerate()
                .filter(|(_, a)| a.as_str() == *element);
            let (Some((i, _)), None) = (hits.next(), hits.next()) else {
                return Err((
                    before_span.clone(),
                    format!("options_before must name exactly one element of args (`{element}`)"),
                ));
            };
            i.checked_sub(defaults.len())
                .filter(|at| args.get(*at..i) == Some(&defaults[..]))
        }
        None if defaults.is_empty() => Some(args.len()),
        None => args.windows(defaults.len()).position(|w| w == defaults),
    };
    let Some(at) = at else {
        return Err((
            span,
            format!(
                "the options' defaults ({}) must appear in args together, in the order the options are declared{}",
                defaults.join(" "),
                if before.is_some() { ", right before options_before" } else { "" }
            ),
        ));
    };
    let end = at + defaults.len();
    let set = OptionSet {
        options,
        prefix: args.get(..at).unwrap_or_default().to_vec(),
        suffix: args.get(end..).unwrap_or_default().to_vec(),
    };
    // An option's flag in the fixed part could never be turned off.
    for o in &set.options {
        let keys: Vec<&String> = match (&o.kind, &o.shape) {
            (OptionKind::Enum(values), _) => values.iter().filter_map(|v| v.args.first()).collect(),
            (_, Shape::Switch { flag, .. } | Shape::Flag(flag)) => vec![flag],
            (_, Shape::Args(shape)) => shape
                .first()
                .filter(|e| !e.contains(VALUE))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if let Some(k) = keys
            .into_iter()
            .find(|k| set.prefix.contains(k) || set.suffix.contains(k))
        {
            return Err((
                span,
                format!(
                    "option `{}`: {k} is also in the fixed part of args, so the field could not change it",
                    o.id
                ),
            ));
        }
    }
    let back = set.read_back(args);
    if back.as_ref().map(|b| (&b.values, b.raw.is_empty())) != Some((&set.defaults(), true)) {
        return Err((
            span,
            "args do not read back as the options' defaults (an option's flag also appears in the fixed part of args?)".into(),
        ));
    }
    Ok(set)
}

fn convert_option(
    r: RawOption,
    tool: &str,
    args: &[String],
    wordlist: Option<&str>,
    trusted_enums: bool,
) -> Result<OptionDef, OptionError> {
    let id_span = r.id.span();
    let id = r.id.into_inner();
    if !super::def::valid_id(&id) {
        return Err((
            id_span,
            "option id must be 1-64 of a-z 0-9 . _ - (not starting with . or -)".into(),
        ));
    }
    let err = |span: std::ops::Range<usize>, why: String| (span, format!("option `{id}`: {why}"));
    let label = r.label.get_ref().clone();
    if !valid_text(&label, MAX_OPTION_LABEL) {
        return Err(err(
            r.label.span(),
            format!("label must be 1-{MAX_OPTION_LABEL} characters without control characters"),
        ));
    }
    let group = match &r.group {
        Some(g) if !valid_text(g.get_ref(), MAX_GROUP) => {
            return Err(err(
                g.span(),
                format!("group must be 1-{MAX_GROUP} characters without control characters"),
            ))
        }
        Some(g) => g.get_ref().clone(),
        None => DEFAULT_GROUP.to_owned(),
    };
    let text_of = |t: &Option<toml::Spanned<String>>, what: &str| match t {
        Some(h)
            if h.get_ref().chars().count() > MAX_HELP
                || h.get_ref().chars().any(char::is_control) =>
        {
            Err(err(
                h.span(),
                format!("{what} must be at most {MAX_HELP} characters without control characters"),
            ))
        }
        Some(h) => Ok((!h.get_ref().trim().is_empty()).then(|| h.get_ref().clone())),
        None => Ok(None),
    };
    let help = text_of(&r.help, "help")?;
    let placeholder = text_of(&r.placeholder, "placeholder")?;
    let width = match &r.width {
        Some(w) => u16::try_from(*w.get_ref())
            .ok()
            .filter(|w| (2..=MAX_WIDTH).contains(w))
            .ok_or_else(|| err(w.span(), format!("width must be 2-{MAX_WIDTH}")))?,
        None => 8,
    };
    let kind_span = r.kind.span();
    let only = |field: &str, present: bool, span: std::ops::Range<usize>| {
        if present {
            Err(err(span, format!("{field} does not apply to this kind")))
        } else {
            Ok(())
        }
    };
    // Keys that belong to other kinds are refused, not ignored.
    let kind_name = r.kind.get_ref().as_str();
    let span_of = |s: &Option<toml::Spanned<i64>>| s.as_ref().map(toml::Spanned::span);
    if kind_name != "int" {
        only(
            "min",
            r.min.is_some(),
            span_of(&r.min).unwrap_or(kind_span.clone()),
        )?;
        only(
            "max",
            r.max.is_some(),
            span_of(&r.max).unwrap_or(kind_span.clone()),
        )?;
    }
    if kind_name != "enum" {
        if let Some(v) = &r.values {
            only("values", true, v.span())?;
        }
    }
    if kind_name != "list" {
        if let Some(s) = &r.sep {
            only("sep", true, s.span())?;
        }
    }
    if !matches!(kind_name, "list" | "text") {
        if let Some(s) = &r.item {
            only("item", true, s.span())?;
        }
    }
    if kind_name != "path" {
        if let Some(s) = &r.source {
            only("source", true, s.span())?;
        }
    }
    if kind_name != "bool" {
        if let Some(s) = &r.off_flag {
            only("off_flag", true, s.span())?;
        }
    }
    let item_of = |item: &Option<toml::Spanned<String>>| -> Result<Option<ItemKind>, OptionError> {
        match item {
            None => Ok(None),
            Some(i) => ItemKind::parse(i.get_ref()).map(Some).ok_or_else(|| {
                let names: Vec<&str> = ItemKind::ALL.iter().map(|k| k.as_str()).collect();
                err(
                    i.span(),
                    format!("item must be one of {}", names.join(", ")),
                )
            }),
        }
    };
    let flag_of = |f: &toml::Spanned<String>| -> Result<String, OptionError> {
        if valid_flag(f.get_ref()) {
            Ok(f.get_ref().clone())
        } else {
            Err(err(
                f.span(),
                "a flag starts with - and has no spaces, quotes, braces, = or control characters"
                    .into(),
            ))
        }
    };
    let default_span = r.default.as_ref().map_or(kind_span.clone(), |d| d.span());
    let kind = match kind_name {
        "bool" => OptionKind::Bool,
        "int" => {
            let min = r.min.as_ref().map_or(0, |m| *m.get_ref());
            let max = r.max.as_ref().map_or(i64::from(i32::MAX), |m| *m.get_ref());
            if min > max {
                return Err(err(kind_span, "min is larger than max".into()));
            }
            OptionKind::Int { min, max }
        }
        "enum" => {
            let Some(values) = &r.values else {
                return Err(err(
                    kind_span,
                    "an enum needs values = [{ label, args }]".into(),
                ));
            };
            let list = values.get_ref();
            if list.is_empty() || list.len() > MAX_VALUES {
                return Err(err(
                    values.span(),
                    format!("an enum has 1-{MAX_VALUES} values"),
                ));
            }
            let mut out: Vec<EnumValue> = Vec::with_capacity(list.len());
            for v in list {
                if !valid_text(&v.label, MAX_OPTION_LABEL) {
                    return Err(err(
                        values.span(),
                        format!("a value's label must be 1-{MAX_OPTION_LABEL} characters"),
                    ));
                }
                if out.iter().any(|w| w.label == v.label) {
                    return Err(err(
                        values.span(),
                        format!("two values are labelled `{}`", v.label),
                    ));
                }
                if v.args.len() > MAX_FRAGMENT {
                    return Err(err(
                        values.span(),
                        format!("a value adds at most {MAX_FRAGMENT} arguments"),
                    ));
                }
                for a in &v.args {
                    valid_element(a)
                        .map_err(|why| err(values.span(), format!("value `{}`: {why}", v.label)))?;
                }
                if out.iter().any(|w| w.args == v.args) {
                    return Err(err(
                        values.span(),
                        format!("value `{}` adds the same arguments as another", v.label),
                    ));
                }
                out.push(EnumValue {
                    label: v.label.clone(),
                    args: v.args.clone(),
                });
            }
            OptionKind::Enum(out)
        }
        "list" => {
            let sep = match &r.sep {
                None => ',',
                Some(s) => {
                    let mut chars = s.get_ref().chars();
                    match (chars.next(), chars.next()) {
                        (Some(c @ (',' | ':' | ';' | '|')), None) => c,
                        _ => {
                            return Err(err(s.span(), "sep is one of , : ; |".into()));
                        }
                    }
                }
            };
            let item = item_of(&r.item)?.unwrap_or(ItemKind::Word);
            OptionKind::List { sep, item }
        }
        "path" => {
            match &r.source {
                Some(s) if s.get_ref() == "wordlists" => {}
                Some(s) => return Err(err(
                    s.span(),
                    "source must be \"wordlists\" (a path is chosen from a registry, never typed)"
                        .into(),
                )),
                None => {
                    return Err(err(
                        kind_span,
                        "a path option needs source = \"wordlists\"".into(),
                    ))
                }
            }
            if wordlist.is_none() {
                return Err(err(
                    kind_span,
                    "a wordlists path option needs the action's wordlist".into(),
                ));
            }
            for (present, f) in [(r.flag.is_some(), "flag"), (r.args.is_some(), "args")] {
                only(f, present, kind_span.clone())?;
            }
            OptionKind::Path
        }
        "text" => OptionKind::Text {
            item: item_of(&r.item)?,
        },
        _ => {
            return Err(err(
                kind_span,
                "kind must be bool, int, enum, list, path or text".into(),
            ))
        }
    };
    let shape = match (&kind, &r.flag, &r.off_flag, &r.args) {
        (OptionKind::Bool, Some(f), None, None) => Shape::Switch {
            flag: flag_of(f)?,
            when_on: true,
        },
        (OptionKind::Bool, None, Some(f), None) => Shape::Switch {
            flag: flag_of(f)?,
            when_on: false,
        },
        (OptionKind::Bool, _, _, _) => {
            return Err(err(
                kind_span,
                "a bool has exactly one of flag or off_flag".into(),
            ))
        }
        (OptionKind::Enum(_) | OptionKind::Path, None, None, None) => Shape::None,
        (OptionKind::Enum(_), _, _, _) => {
            return Err(err(
                kind_span,
                "an enum's values carry its arguments (no flag or args)".into(),
            ))
        }
        (_, Some(f), None, None) => Shape::Flag(flag_of(f)?),
        (_, None, None, Some(a)) => {
            let shape = a.get_ref();
            let count: usize = shape.iter().map(|e| e.matches(VALUE).count()).sum();
            if shape.is_empty() || shape.len() > MAX_FRAGMENT || count != 1 {
                return Err(err(
                    a.span(),
                    format!("args has 1-{MAX_FRAGMENT} elements and {VALUE} exactly once"),
                ));
            }
            for e in shape {
                valid_element(&e.replace(VALUE, "x")).map_err(|why| err(a.span(), why))?;
            }
            Shape::Args(shape.clone())
        }
        _ => return Err(err(kind_span, "set flag or args (not both)".into())),
    };
    let default = match (&kind, r.default.as_ref().map(toml::Spanned::get_ref)) {
        (OptionKind::Bool, Some(toml::Value::Boolean(b))) => OptionValue::Bool(*b),
        (OptionKind::Bool, None) => OptionValue::Bool(false),
        (OptionKind::Enum(values), Some(toml::Value::String(s))) => values
            .iter()
            .position(|v| v.label == *s)
            .map(OptionValue::Choice)
            .ok_or_else(|| {
                err(
                    default_span.clone(),
                    format!("default `{s}` is not one of the values"),
                )
            })?,
        (OptionKind::Enum(values), None) => values
            .iter()
            .position(|v| v.args.is_empty())
            .map(OptionValue::Choice)
            .ok_or_else(|| {
                err(
                    kind_span.clone(),
                    "name the default value (no value adds nothing)".into(),
                )
            })?,
        (OptionKind::Int { .. }, Some(toml::Value::Integer(n))) => OptionValue::Text(n.to_string()),
        (OptionKind::List { .. } | OptionKind::Text { .. }, Some(toml::Value::String(s))) => {
            OptionValue::Text(s.clone())
        }
        (OptionKind::Path, Some(toml::Value::String(s))) if Some(s.as_str()) == wordlist => {
            OptionValue::Text(s.clone())
        }
        (OptionKind::Path, None) => OptionValue::Text(wordlist.unwrap_or_default().to_owned()),
        (OptionKind::Path, Some(_)) => {
            return Err(err(
                default_span,
                "a wordlists path's default is the action's wordlist".into(),
            ))
        }
        (OptionKind::Int { .. } | OptionKind::List { .. } | OptionKind::Text { .. }, None) => {
            OptionValue::Text(String::new())
        }
        _ => {
            return Err(err(
                default_span,
                format!("default does not fit kind {}", kind.as_str()),
            ))
        }
    };
    let o = OptionDef {
        id: id.clone(),
        label,
        group,
        help,
        placeholder,
        width,
        kind,
        shape,
        default,
    };
    o.check(&o.default)
        .map_err(|why| err(default_span.clone(), format!("default: {why}")))?;
    // The loader refuses what the edit rules would refuse in an edit:
    // every value an option can render (a sample for typed ones).
    let samples: Vec<OptionValue> = match &o.kind {
        OptionKind::Bool => vec![OptionValue::Bool(true), OptionValue::Bool(false)],
        OptionKind::Enum(values) => (0..values.len()).map(OptionValue::Choice).collect(),
        OptionKind::Path => Vec::new(),
        OptionKind::Int { min, .. } => vec![OptionValue::Text(min.to_string())],
        OptionKind::List { item, .. } | OptionKind::Text { item: Some(item) } => {
            vec![OptionValue::Text(item.sample().to_owned())]
        }
        OptionKind::Text { item: None } => vec![OptionValue::Text("x".to_owned())],
    };
    for v in samples {
        let fragment = o.fragment(&v);
        for e in &fragment {
            valid_element(e).map_err(|why| err(kind_span.clone(), why))?;
        }
        // The definition vouches for its own arguments, as for an edit.
        let trusted = trusted_enums && matches!(o.kind, OptionKind::Enum(_));
        if let Some((_, why)) = (!trusted)
            .then(|| super::edit_rules::refused(tool, &fragment, args))
            .flatten()
        {
            return Err(err(
                kind_span.clone(),
                format!("refused by the edit rules: {why}"),
            ));
        }
    }
    Ok(o)
}

/// Why [`split_words`] could not split a line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SplitError(pub String);

/// Splits a raw argument line into words, without a shell: blanks
/// separate, `'…'` keeps everything literal, `"…"` keeps all but `\"` and
/// `\\`, a `\` outside quotes keeps the next character. Nothing is
/// expanded. A quoted empty word (`''`) is a word.
pub fn split_words(line: &str) -> Result<Vec<String>, SplitError> {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(SplitError("a ' is not closed".into())),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => return Err(SplitError("a \" is not closed".into())),
                        },
                        Some(c) => word.push(c),
                        None => return Err(SplitError("a \" is not closed".into())),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some(c) => word.push(c),
                    None => return Err(SplitError("a \\ ends the line".into())),
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Joins words so [`split_words`] gives them back (POSIX quoting).
pub fn join_words(words: &[String]) -> String {
    words
        .iter()
        .map(|w| crate::tools::shell_quote(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A count written short with a dot (`512`, `4.7k`, `1.2M`), as HEXE
/// writes counts (user decision, G2).
pub fn short_count(n: u64) -> String {
    // One decimal below 100 of a unit (`4.7k`), none above (`250k`).
    let short = |n: u64, unit: u64, suffix: &str| {
        let tenths = (n.saturating_mul(10) + unit / 2) / unit;
        if tenths >= 1000 {
            format!("{}{suffix}", (n + unit / 2) / unit)
        } else if tenths.is_multiple_of(10) {
            format!("{}{suffix}", tenths / 10)
        } else {
            format!("{}.{}{suffix}", tenths / 10, tenths % 10)
        }
    };
    match n {
        0..=999 => n.to_string(),
        1_000..=999_499 => short(n, 1_000, "k"),
        _ => short(n, 1_000_000, "M"),
    }
}

#[cfg(test)]
mod tests;
