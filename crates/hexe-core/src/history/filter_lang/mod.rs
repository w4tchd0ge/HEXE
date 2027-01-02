//! The history filter language (playtest E9, phase 1; proposal
//! `docs/design/proposals/playtest-E9-filter-language.md`).
//!
//! One pure parser for every history list (Traffic › proxy and all): plain
//! words stay a substring search, `field:value` terms narrow by an indexed
//! column. Grammar (phase 1 builds all of it; [`lower`] refuses `OR`):
//!
//! ```text
//! query = or
//! or    = and { ("OR" | "|") and }
//! and   = unary { unary }               juxtaposition is AND
//! unary = { "-" | "NOT" } atom           -host:cdn.test, NOT status:404
//! atom  = "(" or ")" | term | text
//! term  = field ":" [cmp] value { "," value }   cmp: > >= < <= =
//! value = word | "quoted string"         \" and \\ escape inside quotes
//! ```
//!
//! A word is a term only when the part before its first `:` names a field
//! ([`Field`]); anything else (`http://x`, `a:b`) is searched as text, so
//! nobody has to learn the language to keep today's behaviour. `-` and
//! `NOT` negate only a term or a group (`-foo` is the text `-foo`).
//!
//! Every node carries the byte span it was read from, so an error marks
//! the exact place in what was typed ([`FilterError::span`]). Parsing never
//! panics and never recurses deeper than [`MAX_DEPTH`] groups: the text is
//! typed by the user but also arrives from pivots and saved sessions.

mod edit;
pub(super) mod lower;
#[cfg(test)]
mod tests;

use std::fmt;

pub use edit::{add_value, append_term, remove_field, remove_values, term_values};
pub use lower::{
    duration_text, lower, parse_duration, status_range, FilterQuery, MimeSet, MAX_LAST,
    MIME_PRESETS, STATIC_KINDS,
};

/// Most nested groups (and negations in a row) a query may have.
pub const MAX_DEPTH: usize = 32;

/// The longest filter text read, in bytes (the filter field keeps 1024
/// chars; a pivot's text is far shorter).
pub const MAX_FILTER_BYTES: usize = 8192;

/// A byte range of the filter text (`start..end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// First byte.
    pub start: usize,
    /// One past the last byte.
    pub end: usize,
}

impl Span {
    /// The span `start..end`.
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// The span covering both.
    pub fn to(self, other: Span) -> Span {
        Span::new(self.start.min(other.start), self.end.max(other.end))
    }
}

/// A field a term can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Field {
    /// Host, exact or a `*` glob, any of a list.
    Host,
    /// Port, a number, a range or a comparison.
    Port,
    /// Rows at or below a request path.
    Path,
    /// Method (upper-cased; `=` keeps the case).
    Method,
    /// Status: `404`, `4xx`, `400..499`, `>=500`.
    Status,
    /// Response content class (`json`, `html`, …).
    Mime,
    /// The tool that sent the request.
    Source,
    /// One scan task's rows.
    Scan,
    /// In scope (`yes`) or not (`no`).
    Scope,
    /// With query or body parameters.
    Params,
    /// `yes` hides images, fonts, CSS, scripts and media.
    Static,
    /// `yes` applies the view's hide list, `no` lifts it.
    Assets,
    /// Started within the last duration (`5m`).
    Since,
    /// The newest N matching rows.
    Last,
    /// Marked rows: `yes`, `no`, or colours.
    Mark,
    /// Rows with a comment (`yes`) or without (`no`).
    Note,
    /// Rows with any of these tags (`*` stands for any text).
    Tag,
}

/// What the completion menu and the help say about a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldInfo {
    /// The field.
    pub field: Field,
    /// Its name as typed.
    pub name: &'static str,
    /// The kind of value it takes.
    pub kind: &'static str,
    /// A whole example term.
    pub example: &'static str,
}

impl Field {
    /// Every field, in completion order (the most used first).
    pub const ALL: [Field; 17] = [
        Self::Host,
        Self::Status,
        Self::Method,
        Self::Path,
        Self::Port,
        Self::Mime,
        Self::Since,
        Self::Last,
        Self::Scope,
        Self::Params,
        Self::Source,
        Self::Tag,
        Self::Mark,
        Self::Note,
        Self::Static,
        Self::Assets,
        Self::Scan,
    ];

    /// The name as typed (`host`).
    pub const fn name(self) -> &'static str {
        self.info().name
    }

    /// Name, kind and example.
    pub const fn info(self) -> FieldInfo {
        let (name, kind, example) = match self {
            Self::Host => ("host", "host or *.glob", "host:*.example.com"),
            Self::Port => ("port", "port or range", "port:8000..8999"),
            Self::Path => ("path", "path prefix", "path:/api"),
            Self::Method => ("method", "methods", "method:POST,PUT"),
            Self::Status => ("status", "status or class", "status:4xx"),
            Self::Mime => ("mime", "content class", "mime:json"),
            Self::Source => ("source", "tool", "source:recast"),
            Self::Scan => ("scan", "scan id", "scan:q-…"),
            Self::Scope => ("scope", "yes or no", "scope:yes"),
            Self::Params => ("params", "yes or no", "params:yes"),
            Self::Static => ("static", "yes hides", "static:yes"),
            Self::Assets => ("assets", "yes or no", "assets:no"),
            Self::Since => ("since", "duration", "since:5m"),
            Self::Last => ("last", "count", "last:500"),
            Self::Mark => ("mark", "yes, no or colours", "mark:red"),
            Self::Note => ("note", "yes or no", "note:yes"),
            Self::Tag => ("tag", "tags or *", "tag:\"pdf generator\""),
        };
        FieldInfo {
            field: self,
            name,
            kind,
            example,
        }
    }

    /// The field a name means (case-insensitive; `tool` is `source`).
    pub fn from_name(name: &str) -> Option<Field> {
        let lower = name.to_ascii_lowercase();
        if lower == "tool" {
            return Some(Self::Source);
        }
        Self::ALL.into_iter().find(|f| f.name() == lower)
    }

    /// True for the yes/no fields.
    pub const fn is_flag(self) -> bool {
        matches!(
            self,
            Self::Scope | Self::Params | Self::Static | Self::Assets | Self::Note
        )
    }
}

/// Fields of later phases: a term naming one is an error (rather than a
/// silent text search for `size:>10k`).
pub const PLANNED_FIELDS: [&str; 14] = [
    "url",
    "ext",
    "size",
    "reqsize",
    "time",
    "title",
    "req",
    "resp",
    "req.header",
    "resp.header",
    "req.body",
    "resp.body",
    "param",
    "dedupe",
];

/// The fields whose name starts with `prefix` (case-insensitive), in
/// [`Field::ALL`] order. An empty prefix lists none.
pub fn complete_field(prefix: &str) -> Vec<FieldInfo> {
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Vec::new();
    }
    let lower = prefix.to_ascii_lowercase();
    Field::ALL
        .into_iter()
        .filter(|f| f.name().starts_with(&lower) && f.name() != lower)
        .map(Field::info)
        .collect()
}

/// A comparison before a term's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmp {
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `=` (exact; for `method:` it keeps the case).
    Eq,
}

impl Cmp {
    /// As typed.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Eq => "=",
        }
    }
}

/// One value of a term (`a` of `host:a,b`), unquoted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// The text, quotes and escapes removed.
    pub text: String,
    /// Where it was typed (quotes included).
    pub span: Span,
}

/// A `field:value` term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// The field.
    pub field: Field,
    /// The comparison, if any.
    pub cmp: Option<Cmp>,
    /// The values (any of them matches).
    pub values: Vec<Value>,
    /// The field name's span.
    pub key_span: Span,
    /// The whole term.
    pub span: Span,
}

/// Searched-for text: one word, or a quoted string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// The text, quotes and escapes removed.
    pub text: String,
    /// Where it was typed.
    pub span: Span,
}

/// A parsed filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Searched-for text.
    Text(Text),
    /// A term.
    Term(Term),
    /// `-x` or `NOT x`.
    Not {
        /// What is negated.
        inner: Box<Expr>,
        /// The whole negation.
        span: Span,
    },
    /// `( … )`.
    Group {
        /// The query inside.
        inner: Box<Expr>,
        /// From `(` to `)`.
        span: Span,
    },
    /// Every one of them (two or more).
    And(Vec<Expr>),
    /// Any of them (two or more).
    Or {
        /// The alternatives.
        items: Vec<Expr>,
        /// The `OR` / `|` operators.
        ops: Vec<Span>,
    },
}

impl Expr {
    /// The bytes it was read from.
    pub fn span(&self) -> Span {
        match self {
            Self::Text(t) => t.span,
            Self::Term(t) => t.span,
            Self::Not { span, .. } | Self::Group { span, .. } => *span,
            Self::And(items) | Self::Or { items, .. } => {
                let first = items.first().map(Expr::span).unwrap_or_default();
                items.iter().fold(first, |acc, e| acc.to(e.span()))
            }
        }
    }

    /// The top-level items of an AND (itself when it is not one).
    pub fn items(&self) -> Vec<&Expr> {
        match self {
            Self::And(items) => items.iter().collect(),
            other => vec![other],
        }
    }
}

/// Why a filter cannot be used: where, and what was expected there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterError {
    /// The bytes at fault.
    pub span: Span,
    /// One line: `size: expected a size like 10k`.
    pub message: String,
}

impl FilterError {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FilterError {}

/// Something worth saying about a filter that still works (`stat:` is
/// searched as text; did you mean `status:`?).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterHint {
    /// The bytes it is about.
    pub span: Span,
    /// One line.
    pub message: String,
}

/// A parsed filter text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// The query (`None`: nothing but spaces).
    pub expr: Option<Expr>,
    /// Hints (a near-miss field name).
    pub hints: Vec<FilterHint>,
}

/// Parses a filter text. Never panics.
pub fn parse(input: &str) -> Result<Parsed, FilterError> {
    if input.len() > MAX_FILTER_BYTES {
        let at = (0..=MAX_FILTER_BYTES)
            .rev()
            .find(|i| input.is_char_boundary(*i))
            .unwrap_or(0);
        return Err(FilterError::new(
            Span::new(at, input.len()),
            "the filter is too long",
        ));
    }
    let mut hints = Vec::new();
    let toks = lex(input, &mut hints)?;
    let mut p = Parser { toks, at: 0 };
    let expr = p.or(0)?;
    if let Some(t) = p.toks.get(p.at) {
        // Only a `)` the lexer let through can be left over.
        return Err(FilterError::new(t.span(), "unexpected )"));
    }
    Ok(Parsed { expr, hints })
}

// ---- lexer ------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Tok {
    LParen(Span),
    RParen(Span),
    Or(Span),
    /// The keyword `NOT` (an operator only before a term or a group).
    Not(Span),
    /// `-` right before `(`.
    Minus(Span),
    /// `-` right before a term.
    NegTerm(Span, Term),
    Term(Term),
    Text(Text),
}

impl Tok {
    fn span(&self) -> Span {
        match self {
            Self::LParen(s) | Self::RParen(s) | Self::Or(s) | Self::Not(s) | Self::Minus(s) => *s,
            Self::NegTerm(s, t) => s.to(t.span),
            Self::Term(t) => t.span,
            Self::Text(t) => t.span,
        }
    }
}

/// The char at byte `i`, if any.
fn char_at(s: &str, i: usize) -> Option<char> {
    s.get(i..).and_then(|r| r.chars().next())
}

/// Reads a quoted string starting at the `"` at byte `start`: the text and
/// the byte after the closing quote.
fn read_quoted(s: &str, start: usize) -> Result<(String, usize), FilterError> {
    let mut out = String::new();
    let mut i = start + 1;
    while let Some(c) = char_at(s, i) {
        match c {
            '"' => return Ok((out, i + 1)),
            '\\' => {
                let next = char_at(s, i + 1);
                match next {
                    Some(n @ ('"' | '\\')) => {
                        out.push(n);
                        i += 2;
                    }
                    _ => {
                        out.push('\\');
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    Err(FilterError::new(
        Span::new(start, s.len()),
        "missing closing \" (a \\\" inside quotes is a quote)",
    ))
}

/// The end of the run of non-space chars starting at `i`.
fn word_end(s: &str, i: usize) -> usize {
    s.get(i..)
        .and_then(|r| r.find(char::is_whitespace))
        .map_or(s.len(), |n| i + n)
}

/// A field-name candidate at `i`: ASCII letters, digits, `.` and `_` up to
/// a `:`. Returns the name's end (the `:`'s byte).
fn key_end(s: &str, i: usize) -> Option<usize> {
    let rest = s.get(i..)?;
    let n = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'_')
        .count();
    (n > 0 && rest.as_bytes().get(n) == Some(&b':')).then_some(i + n)
}

/// Levenshtein distance, for near-miss field names (short ASCII names).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != *cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev.last().copied().unwrap_or(0)
}

/// The field a mistyped name most likely meant (`stat` → `status`).
pub fn near_field(name: &str) -> Option<Field> {
    let lower = name.to_ascii_lowercase();
    if lower.len() < 2 || lower.len() > 12 || !lower.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Field::ALL
        .into_iter()
        .filter(|f| {
            let n = f.name();
            (lower.len() >= 3 && n.starts_with(&lower))
                || (lower.len() >= 4 && distance(&lower, n) <= 2)
                || (lower.len() == 3 && distance(&lower, n) <= 1)
        })
        .min_by_key(|f| distance(&lower, f.name()))
}

fn lex(s: &str, hints: &mut Vec<FilterHint>) -> Result<Vec<Tok>, FilterError> {
    let mut toks = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(c) = char_at(s, i) {
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        if c == '(' {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(FilterError::new(Span::new(i, i + 1), "too many nested ( )"));
            }
            toks.push(Tok::LParen(Span::new(i, i + 1)));
            i += 1;
            continue;
        }
        if c == ')' && depth > 0 {
            depth -= 1;
            toks.push(Tok::RParen(Span::new(i, i + 1)));
            i += 1;
            continue;
        }
        if c == '"' {
            let (text, end) = read_quoted(s, i)?;
            toks.push(Tok::Text(Text {
                text,
                span: Span::new(i, end),
            }));
            i = closing_parens(s, end, &mut depth, &mut toks)?;
            continue;
        }
        let neg = c == '-';
        let body = if neg { i + 1 } else { i };
        if neg && char_at(s, body) == Some('(') {
            toks.push(Tok::Minus(Span::new(i, body)));
            i = body;
            continue;
        }
        if let Some(colon) = key_end(s, body) {
            let key = s.get(body..colon).unwrap_or_default();
            if let Some(field) = Field::from_name(key) {
                let (term, end, stripped) = read_term(s, field, Span::new(body, colon), depth)?;
                let term_end = term.span.end;
                toks.push(if neg {
                    Tok::NegTerm(Span::new(i, body), term)
                } else {
                    Tok::Term(term)
                });
                // `)`s at the end of the last bare value close groups.
                for k in 0..stripped {
                    toks.push(Tok::RParen(Span::new(term_end + k, term_end + k + 1)));
                }
                depth -= stripped;
                i = if stripped == 0 {
                    closing_parens(s, end, &mut depth, &mut toks)?
                } else {
                    end
                };
                continue;
            }
            let lower = key.to_ascii_lowercase();
            if PLANNED_FIELDS.contains(&lower.as_str()) {
                return Err(FilterError::new(
                    Span::new(body, colon + 1),
                    format!("{lower}: is not available yet (a later version of the filter)"),
                ));
            }
            if let Some(f) = near_field(key) {
                hints.push(FilterHint {
                    span: Span::new(body, colon + 1),
                    message: format!(
                        "{key}: is not a field and is searched as text · did you mean {}:?",
                        f.name()
                    ),
                });
            }
        }
        // A plain word, up to the next space; `)`s at its end close open
        // groups.
        let mut end = word_end(s, i);
        let mut closes = 0;
        while depth > closes && end > i && s.as_bytes().get(end - 1) == Some(&b')') {
            end -= 1;
            closes += 1;
        }
        let word = s.get(i..end).unwrap_or_default();
        let span = Span::new(i, end);
        match word {
            "OR" | "|" => toks.push(Tok::Or(span)),
            "NOT" => toks.push(Tok::Not(span)),
            _ => toks.push(Tok::Text(Text {
                text: word.to_owned(),
                span,
            })),
        }
        for k in 0..closes {
            toks.push(Tok::RParen(Span::new(end + k, end + k + 1)));
        }
        depth -= closes;
        i = end + closes;
    }
    Ok(toks)
}

/// After a quoted string ending at `end`: `)`s closing open groups, then a
/// space or the end. Returns where to go on.
fn closing_parens(
    s: &str,
    mut end: usize,
    depth: &mut usize,
    toks: &mut Vec<Tok>,
) -> Result<usize, FilterError> {
    while *depth > 0 && s.as_bytes().get(end) == Some(&b')') {
        toks.push(Tok::RParen(Span::new(end, end + 1)));
        *depth -= 1;
        end += 1;
    }
    match char_at(s, end) {
        None => Ok(end),
        Some(c) if c.is_whitespace() => Ok(end),
        Some(c) => Err(FilterError::new(
            Span::new(end, end + c.len_utf8()),
            "a space is expected after the closing \"",
        )),
    }
}

/// Reads the value part of a term whose name spans `key`. Returns the
/// term, the byte after it and how many `)`s were taken off the end of its
/// last bare value (they close groups; `depth` says how many may be).
fn read_term(
    s: &str,
    field: Field,
    key: Span,
    depth: usize,
) -> Result<(Term, usize, usize), FilterError> {
    let mut i = key.end + 1;
    let rest = s.get(i..).unwrap_or_default();
    let cmp = [
        (">=", Cmp::Ge),
        ("<=", Cmp::Le),
        (">", Cmp::Gt),
        ("<", Cmp::Lt),
        ("=", Cmp::Eq),
    ]
    .into_iter()
    .find(|(p, _)| rest.starts_with(p));
    if let Some((p, _)) = cmp {
        i += p.len();
    }
    let cmp = cmp.map(|(_, c)| c);
    let mut values: Vec<(Value, bool)> = Vec::new();
    loop {
        match char_at(s, i) {
            Some('"') => {
                let (text, end) = read_quoted(s, i)?;
                values.push((
                    Value {
                        text,
                        span: Span::new(i, end),
                    },
                    true,
                ));
                i = end;
            }
            Some(c) if !c.is_whitespace() && c != ',' => {
                let stop = s
                    .get(i..)
                    .and_then(|r| r.find(|c: char| c.is_whitespace() || c == ','))
                    .map_or(s.len(), |n| i + n);
                values.push((
                    Value {
                        text: s.get(i..stop).unwrap_or_default().to_owned(),
                        span: Span::new(i, stop),
                    },
                    false,
                ));
                i = stop;
            }
            // An empty item (`a,,b`, a trailing `,`) is skipped.
            _ => {}
        }
        if char_at(s, i) == Some(',') {
            i += 1;
            continue;
        }
        break;
    }
    let mut stripped = 0;
    if let Some((last, false)) = values.last_mut() {
        while depth > stripped && last.text.ends_with(')') {
            last.text.pop();
            last.span.end -= 1;
            stripped += 1;
        }
        if last.text.is_empty() {
            values.pop();
        }
    }
    if values.is_empty() {
        let name = field.name();
        return Err(FilterError::new(
            Span::new(key.start, i),
            format!("{name}: needs a value, like {}", field.info().example),
        ));
    }
    let end = values.last().map_or(i, |(v, _)| v.span.end);
    Ok((
        Term {
            field,
            cmp,
            values: values.into_iter().map(|(v, _)| v).collect(),
            key_span: key,
            span: Span::new(key.start, end),
        },
        i,
        stripped,
    ))
}

// ---- parser -----------------------------------------------------------------

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn or(&mut self, depth: usize) -> Result<Option<Expr>, FilterError> {
        if let Some(Tok::Or(s)) = self.peek() {
            return Err(FilterError::new(*s, "OR needs a term before it"));
        }
        let Some(first) = self.and(depth)? else {
            return Ok(None);
        };
        let mut items = vec![first];
        let mut ops = Vec::new();
        while let Some(Tok::Or(s)) = self.peek() {
            let s = *s;
            self.at += 1;
            match self.and(depth)? {
                Some(e) => {
                    items.push(e);
                    ops.push(s);
                }
                None => return Err(FilterError::new(s, "OR needs a term after it")),
            }
        }
        Ok(Some(if items.len() == 1 {
            items.swap_remove(0)
        } else {
            Expr::Or { items, ops }
        }))
    }

    fn and(&mut self, depth: usize) -> Result<Option<Expr>, FilterError> {
        let mut items = Vec::new();
        while let Some(t) = self.peek() {
            if matches!(t, Tok::Or(_) | Tok::RParen(_)) {
                break;
            }
            items.push(self.unary(depth)?);
        }
        Ok(match items.len() {
            0 => None,
            1 => items.pop(),
            _ => Some(Expr::And(items)),
        })
    }

    /// True if the token at `at` can be negated: a term or a group, after
    /// any number of `NOT`s.
    fn negatable(&self, mut at: usize) -> bool {
        loop {
            match self.toks.get(at) {
                Some(Tok::Not(_)) => at += 1,
                Some(Tok::Term(_) | Tok::NegTerm(..) | Tok::LParen(_) | Tok::Minus(_)) => {
                    return true
                }
                _ => return false,
            }
        }
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, FilterError> {
        // Negations are counted, not recursed into, so `NOT NOT …` of any
        // length costs no stack.
        let mut negs: Vec<Span> = Vec::new();
        loop {
            if negs.len() > MAX_DEPTH {
                let at = negs.last().copied().unwrap_or_default();
                return Err(FilterError::new(at, "too many negations in a row"));
            }
            match self.peek() {
                Some(Tok::Minus(s)) => {
                    negs.push(*s);
                    self.at += 1;
                }
                Some(Tok::Not(s)) if self.negatable(self.at + 1) => {
                    negs.push(*s);
                    self.at += 1;
                }
                _ => break,
            }
        }
        let atom = self.atom(depth)?;
        Ok(negs.into_iter().rev().fold(atom, |inner, s| {
            let span = s.to(inner.span());
            Expr::Not {
                inner: Box::new(inner),
                span,
            }
        }))
    }

    fn atom(&mut self, depth: usize) -> Result<Expr, FilterError> {
        let Some(tok) = self.toks.get(self.at).cloned() else {
            let end = self.toks.last().map_or(0, |t| t.span().end);
            return Err(FilterError::new(
                Span::new(end, end),
                "a term or a word is expected here",
            ));
        };
        self.at += 1;
        match tok {
            Tok::Term(t) => Ok(Expr::Term(t)),
            Tok::NegTerm(s, t) => {
                let span = s.to(t.span);
                Ok(Expr::Not {
                    inner: Box::new(Expr::Term(t)),
                    span,
                })
            }
            Tok::Text(t) => Ok(Expr::Text(t)),
            Tok::Not(s) => Ok(Expr::Text(Text {
                text: "NOT".to_owned(),
                span: s,
            })),
            Tok::LParen(open) => {
                if depth >= MAX_DEPTH {
                    return Err(FilterError::new(open, "too many nested ( )"));
                }
                let inner = self.or(depth + 1)?;
                match (self.peek(), inner) {
                    (Some(Tok::RParen(close)), Some(inner)) => {
                        let span = open.to(*close);
                        self.at += 1;
                        Ok(Expr::Group {
                            inner: Box::new(inner),
                            span,
                        })
                    }
                    (Some(Tok::RParen(close)), None) => {
                        Err(FilterError::new(open.to(*close), "empty ( )"))
                    }
                    _ => Err(FilterError::new(open, "missing ) for this (")),
                }
            }
            Tok::RParen(s) => Err(FilterError::new(s, "unexpected )")),
            Tok::Or(s) => Err(FilterError::new(s, "OR needs a term before it")),
            Tok::Minus(s) => Err(FilterError::new(s, "- needs a term after it")),
        }
    }
}

// ---- printing ---------------------------------------------------------------

/// True if `text` must be quoted to read back as one plain word. A `)` in
/// front counts too: bare inside a group it closes the group.
fn needs_quotes(text: &str) -> bool {
    text.is_empty()
        || matches!(text, "OR" | "|" | "NOT")
        || text.starts_with(['(', ')', '-'])
        || text.ends_with(')')
        || text
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\\' | ':' | ','))
}

/// `text` as a quoted string (`"a \"b\""`).
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// `text` as searched-for text: as is when it reads back as one word,
/// else quoted.
pub fn text_word(text: &str) -> String {
    if needs_quotes(text) {
        quote(text)
    } else {
        text.to_owned()
    }
}

/// A term value as typed: quoted when it holds a space, a quote, a `,` or
/// a `)` at its end (or starts with a comparison or a quote).
pub fn value_word(text: &str) -> String {
    let plain = !text.is_empty()
        && !text.starts_with(['>', '<', '=', '"'])
        && !text.ends_with(')')
        && !text
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | ','));
    if plain {
        text.to_owned()
    } else {
        quote(text)
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.field.name())?;
        if let Some(c) = self.cmp {
            f.write_str(c.as_str())?;
        }
        let values: Vec<String> = self.values.iter().map(|v| value_word(&v.text)).collect();
        f.write_str(&values.join(","))
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(t) => f.write_str(&text_word(&t.text)),
            Self::Term(t) => t.fmt(f),
            Self::Not { inner, .. } => match inner.as_ref() {
                Expr::Term(_) | Expr::Group { .. } => write!(f, "-{inner}"),
                // `-` before text is text; NOT keeps the meaning.
                other => write!(f, "NOT {other}"),
            },
            Self::Group { inner, .. } => write!(f, "({inner})"),
            Self::And(items) => {
                for (i, e) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    match e {
                        // An OR inside an AND only comes from a group.
                        Expr::Or { .. } => write!(f, "({e})")?,
                        e => e.fmt(f)?,
                    }
                }
                Ok(())
            }
            Self::Or { items, .. } => {
                for (i, e) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" OR ")?;
                    }
                    match e {
                        Expr::Or { .. } => write!(f, "({e})")?,
                        e => e.fmt(f)?,
                    }
                }
                Ok(())
            }
        }
    }
}
