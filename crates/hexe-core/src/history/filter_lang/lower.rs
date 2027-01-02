//! From a parsed filter to what a [`HistoryQuery`] holds (phase 1: an AND
//! of terms, each term an indexed column, negation of a term or of a group
//! of terms). `OR` and negated words are refused with their span.

use std::ops::RangeInclusive;
use std::time::Duration;

use super::{Cmp, Expr, Field, FilterError, Parsed, Span, Term, Value};
use crate::history::{Highlight, HistoryQuery, MimeKind, ToolSource, MAX_ALSO_HOSTS};
use crate::scanner::ScanId;

/// Kinds `static:yes` hides: images, fonts, CSS, scripts and media.
pub const STATIC_KINDS: [MimeKind; 5] = [
    MimeKind::Image,
    MimeKind::Font,
    MimeKind::Css,
    MimeKind::Script,
    MimeKind::Media,
];

/// `mime:` names wider than one kind (the old MIME chip's presets).
pub const MIME_PRESETS: [(&str, &[MimeKind]); 2] = [
    (
        "text",
        &[MimeKind::Text, MimeKind::Form, MimeKind::Multipart],
    ),
    (
        "binary",
        &[MimeKind::Font, MimeKind::Media, MimeKind::Binary],
    ),
];

/// The most rows `last:` asks for.
pub const MAX_LAST: u32 = 1_000_000;

/// The longest `since:` (ten years).
const MAX_SINCE: Duration = Duration::from_secs(3650 * 86_400);

/// A set of MIME kinds in `mime:` order, as a term reads it.
pub type MimeSet = Vec<MimeKind>;

/// What a filter asks for, ready to write into a [`HistoryQuery`]. Each
/// list is "any of"; the fields together are "all of".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilterQuery {
    /// The words, joined by one space: one substring.
    pub text: Option<String>,
    /// Exact hosts (case-insensitive).
    pub hosts: Vec<String>,
    /// Host globs (`*.example.com`).
    pub host_globs: Vec<String>,
    /// Ports.
    pub ports: Vec<RangeInclusive<u16>>,
    /// Rows at or below this path.
    pub path: Option<String>,
    /// Methods (exact).
    pub methods: Vec<String>,
    /// Statuses.
    pub status: Vec<RangeInclusive<u16>>,
    /// MIME kinds.
    pub mime: MimeSet,
    /// Tools.
    pub sources: Vec<ToolSource>,
    /// One scan task's session id.
    pub session: Option<String>,
    /// `scope:yes` / `scope:no`.
    pub scope: Option<bool>,
    /// `params:yes` / `params:no`.
    pub params: Option<bool>,
    /// `static:yes`: images, fonts, CSS, scripts and media hidden.
    pub hide_static: bool,
    /// `assets:yes` / `assets:no`: the view's hide list on or off (the
    /// view decides what that list is; `None`: its default).
    pub assets: Option<bool>,
    /// Colours (`mark:red,blue`).
    pub highlights: Vec<Highlight>,
    /// `mark:yes` / `mark:no`.
    pub marked: Option<bool>,
    /// `note:yes` / `note:no`.
    pub noted: Option<bool>,
    /// Tags, folded as they are stored; `*` stands for any text.
    pub tags: Vec<String>,
    /// Started within this long ago.
    pub since: Option<Duration>,
    /// Only the newest this many matching rows.
    pub last: Option<u32>,
    /// Rows matching any of these are left out.
    pub not: Vec<FilterQuery>,
    /// Rows must match each of these too: a second term of a field already
    /// set (`status:4xx status:404` is an AND, like any two terms).
    pub also: Vec<FilterQuery>,
}

impl FilterQuery {
    /// True if it narrows nothing (the hide-list switch aside).
    pub fn is_empty(&self) -> bool {
        let mut bare = self.clone();
        bare.assets = None;
        bare == Self::default()
    }

    /// Writes it into `q` (every field it covers is set, so a query can be
    /// reused). The hide list is the view's: see [`Self::assets`].
    pub fn apply(&self, q: &mut HistoryQuery) {
        q.text = self.text.clone();
        let mut hosts = self.hosts.iter();
        q.host = hosts.next().cloned();
        q.also_hosts = hosts.take(MAX_ALSO_HOSTS).cloned().collect();
        q.host_patterns = self.host_globs.iter().map(|g| like_pattern(g)).collect();
        match self.ports.as_slice() {
            [one] if one.start() == one.end() => {
                q.port = Some(*one.start());
                q.port_ranges = Vec::new();
            }
            ranges => {
                q.port = None;
                q.port_ranges = ranges.to_vec();
            }
        }
        q.path_prefix = self.path.clone();
        let mut methods = self.methods.iter();
        q.method = methods.next().cloned();
        q.also_methods = methods.cloned().collect();
        q.status = self.status.clone();
        let mut kinds = self.mime.clone();
        q.exclude_mime = Vec::new();
        if self.hide_static {
            if kinds.is_empty() {
                q.exclude_mime = STATIC_KINDS.to_vec();
            } else {
                kinds.retain(|k| !STATIC_KINDS.contains(k));
                if kinds.is_empty() {
                    // Only static kinds were asked for and all are hidden:
                    // `Empty` keeps the query meaningful (bodiless rows).
                    kinds.push(MimeKind::Empty);
                }
            }
        }
        q.mime = kinds;
        q.sources = self.sources.clone();
        q.session_id = self.session.clone();
        q.in_scope_only = self.scope == Some(true);
        q.has_params = self.params == Some(true);
        q.highlights = self.highlights.clone();
        q.marked = self.marked;
        q.noted = self.noted;
        q.tags = self.tags.clone();
        q.since = self.since;
        q.last = self.last;
        q.require = self
            .also
            .iter()
            .map(|f| {
                let mut sub = HistoryQuery::default();
                f.apply(&mut sub);
                sub
            })
            .collect();
        q.exclude = self
            .not
            .iter()
            .map(|f| {
                let mut sub = HistoryQuery::default();
                f.apply(&mut sub);
                sub
            })
            .collect();
        if self.scope == Some(false) {
            q.exclude.push(HistoryQuery {
                in_scope_only: true,
                ..HistoryQuery::default()
            });
        }
        if self.params == Some(false) {
            q.exclude.push(HistoryQuery {
                has_params: true,
                ..HistoryQuery::default()
            });
        }
    }
}

/// A `*` glob as a `LIKE … ESCAPE '\'` pattern.
pub(in crate::history) fn like_pattern(glob: &str) -> String {
    let mut out = String::with_capacity(glob.len());
    for c in glob.chars() {
        match c {
            '*' => out.push('%'),
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Lowers a parsed filter. `OR`, a negated word, and a term that makes no
/// sense here are errors with their span.
pub fn lower(parsed: &Parsed) -> Result<FilterQuery, FilterError> {
    let mut out = FilterQuery::default();
    let mut words: Vec<String> = Vec::new();
    if let Some(expr) = &parsed.expr {
        lower_into(expr, &mut out, &mut words, false)?;
    }
    let text = words.join(" ");
    out.text = (!text.trim().is_empty()).then_some(text);
    Ok(out)
}

fn lower_into(
    e: &Expr,
    out: &mut FilterQuery,
    words: &mut Vec<String>,
    negated: bool,
) -> Result<(), FilterError> {
    match e {
        Expr::Text(t) => {
            if negated {
                return Err(FilterError::new(
                    t.span,
                    "words cannot be negated yet; -word searches for \"-word\"",
                ));
            }
            words.push(t.text.clone());
            Ok(())
        }
        Expr::Term(t) => term(t, out, negated),
        Expr::Group { inner, .. } => lower_into(inner, out, words, negated),
        Expr::And(items) => items
            .iter()
            .try_for_each(|i| lower_into(i, out, words, negated)),
        Expr::Or { ops, .. } => Err(FilterError::new(
            ops.first().copied().unwrap_or_default(),
            "OR is not available yet: use one filter per alternative",
        )),
        Expr::Not { inner, span } => {
            let mut inner = inner.as_ref();
            // `-(x)` is `-x`; `- -x` is `x`.
            let mut flips = 1;
            loop {
                match inner {
                    Expr::Group { inner: g, .. } if !matches!(g.as_ref(), Expr::And(_)) => {
                        inner = g
                    }
                    Expr::Not { inner: n, .. } => {
                        flips += 1;
                        inner = n;
                    }
                    _ => break,
                }
            }
            let neg = negated ^ (flips % 2 == 1);
            if !neg {
                return lower_into(inner, out, words, false);
            }
            if let Expr::Term(t) = inner {
                if t.field.is_flag() {
                    return term(t, out, true);
                }
            }
            // Anything else negated is a query of its own whose rows are
            // left out.
            let mut sub = FilterQuery::default();
            let mut sub_words = Vec::new();
            lower_into(inner, &mut sub, &mut sub_words, false)?;
            if !sub_words.is_empty() {
                return Err(FilterError::new(
                    *span,
                    "words cannot be negated yet; negate terms only",
                ));
            }
            if sub.since.is_some() || sub.last.is_some() {
                return Err(FilterError::new(
                    *span,
                    "since: and last: cannot be negated",
                ));
            }
            if sub.hide_static || sub.assets.is_some() {
                return Err(FilterError::new(
                    *span,
                    "static: and assets: cannot be negated inside ( )",
                ));
            }
            if !sub.is_empty() {
                out.not.push(sub);
            }
            Ok(())
        }
    }
}

/// `yes`/`no` (and `true`/`false`, `on`/`off`, `1`/`0`).
fn flag(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "yes" | "y" | "true" | "on" | "1" => Some(true),
        "no" | "n" | "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// A status value: `404`, `4xx`, `400..499` (or `400-499`).
pub fn status_range(v: &str) -> Option<RangeInclusive<u16>> {
    let v = v.to_ascii_lowercase();
    if let Some(d) = v.strip_suffix("xx") {
        let d: u16 = d.parse().ok().filter(|d| (1..=9).contains(d))?;
        return Some(d * 100..=d * 100 + 99);
    }
    if let Some((a, b)) = v.split_once("..").or_else(|| v.split_once('-')) {
        let (a, b): (u16, u16) = (a.parse().ok()?, b.parse().ok()?);
        return (a <= b && b <= 999).then_some(a..=b);
    }
    let s: u16 = v.parse().ok().filter(|s| *s <= 999)?;
    Some(s..=s)
}

/// A number with a comparison as a range within `0..=max`.
fn compared(cmp: Option<Cmp>, n: u16, max: u16) -> Option<RangeInclusive<u16>> {
    match cmp {
        None | Some(Cmp::Eq) => Some(n..=n),
        Some(Cmp::Gt) => n.checked_add(1).filter(|s| *s <= max).map(|s| s..=max),
        Some(Cmp::Ge) => Some(n..=max),
        Some(Cmp::Lt) => n.checked_sub(1).map(|e| 0..=e),
        Some(Cmp::Le) => Some(0..=n),
    }
}

/// A list item's own comparison (`status:4xx,>=500`) when the term has
/// none: the comparison and the rest.
fn item_cmp(cmp: Option<Cmp>, v: &str) -> (Option<Cmp>, &str) {
    if cmp.is_some() {
        return (cmp, v);
    }
    for (p, c) in [
        (">=", Cmp::Ge),
        ("<=", Cmp::Le),
        (">", Cmp::Gt),
        ("<", Cmp::Lt),
        ("=", Cmp::Eq),
    ] {
        if let Some(rest) = v.strip_prefix(p) {
            return (Some(c), rest);
        }
    }
    (None, v)
}

/// A port value: `443`, `8000..8999`, or with a comparison.
fn port_range(cmp: Option<Cmp>, v: &str) -> Option<RangeInclusive<u16>> {
    let (cmp, v) = item_cmp(cmp, v);
    if cmp.is_none() {
        if let Some((a, b)) = v.split_once("..") {
            let (a, b): (u16, u16) = (a.parse().ok()?, b.parse().ok()?);
            return (a <= b).then_some(a..=b);
        }
    }
    compared(cmp, v.parse().ok()?, u16::MAX)
}

/// A duration: `30s`, `5m`, `2h`, `1d`, `1w`, or a sum (`1h30m`).
pub fn parse_duration(v: &str) -> Option<Duration> {
    let mut total: u64 = 0;
    let mut num = String::new();
    let mut any = false;
    for c in v.to_ascii_lowercase().chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let unit: u64 = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            'w' => 7 * 86_400,
            _ => return None,
        };
        let n: u64 = num.parse().ok()?;
        num.clear();
        total = total.checked_add(n.checked_mul(unit)?)?;
        any = true;
    }
    if !num.is_empty() || !any || total == 0 {
        return None;
    }
    let d = Duration::from_secs(total);
    (d <= MAX_SINCE).then_some(d)
}

/// A duration as `since:` writes it (`5m`, `2h`, `1h30m`).
pub fn duration_text(d: Duration) -> String {
    let mut s = d.as_secs();
    let mut out = String::new();
    for (unit, name) in [(86_400, 'd'), (3600, 'h'), (60, 'm'), (1, 's')] {
        if s >= unit {
            out.push_str(&format!("{}{name}", s / unit));
            s %= unit;
        }
    }
    if out.is_empty() {
        out.push_str("0s");
    }
    out
}

/// A `source:` value: a tool name (`ext` is `extension`; the old
/// `repeater` and `intruder` read as Recast and Ritual) or an external
/// tool's name.
fn source(v: &str) -> ToolSource {
    match v.to_ascii_lowercase().as_str() {
        "ext" => ToolSource::Extension,
        other => ToolSource::from_db(other),
    }
}

fn mime_kinds(v: &str) -> Option<Vec<MimeKind>> {
    let lower = v.to_ascii_lowercase();
    if let Some((_, kinds)) = MIME_PRESETS.iter().find(|(n, _)| *n == lower) {
        return Some(kinds.to_vec());
    }
    MimeKind::from_db(&lower).map(|k| vec![k])
}

fn err(span: Span, message: impl Into<String>) -> FilterError {
    FilterError::new(span, message)
}

/// The one value of a single-valued term.
fn one(t: &Term) -> Result<&Value, FilterError> {
    match t.values.as_slice() {
        [v] => Ok(v),
        _ => Err(err(t.span, format!("{}: takes one value", t.field.name()))),
    }
}

fn no_cmp(t: &Term) -> Result<(), FilterError> {
    match t.cmp {
        // `method:=x` is the exact form.
        Some(Cmp::Eq) if t.field == Field::Method => Ok(()),
        Some(c) => Err(err(
            t.span,
            format!("{}: does not take {}", t.field.name(), c.as_str()),
        )),
        None => Ok(()),
    }
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, v: T) {
    if !list.contains(&v) {
        list.push(v);
    }
}

/// True if `out` already holds a term of `field` (a list field).
fn has(out: &FilterQuery, field: Field) -> bool {
    match field {
        Field::Host => !out.hosts.is_empty() || !out.host_globs.is_empty(),
        Field::Port => !out.ports.is_empty(),
        Field::Path => out.path.is_some(),
        Field::Method => !out.methods.is_empty(),
        Field::Status => !out.status.is_empty(),
        Field::Mime => !out.mime.is_empty(),
        Field::Source => !out.sources.is_empty(),
        Field::Scan => out.session.is_some(),
        Field::Mark => !out.highlights.is_empty() || out.marked.is_some(),
        Field::Tag => !out.tags.is_empty(),
        // Settings: the last one wins.
        Field::Scope
        | Field::Params
        | Field::Static
        | Field::Assets
        | Field::Note
        | Field::Since
        | Field::Last => false,
    }
}

/// Adds one term to `out` (`negated`: only for the yes/no fields, whose
/// negation is the other answer). A second term of a list field is ANDed
/// with the first through [`FilterQuery::also`].
fn term(t: &Term, out: &mut FilterQuery, negated: bool) -> Result<(), FilterError> {
    if has(out, t.field) {
        let mut sub = FilterQuery::default();
        term(t, &mut sub, negated)?;
        out.also.push(sub);
        return Ok(());
    }
    let name = t.field.name();
    match t.field {
        Field::Host => {
            no_cmp(t)?;
            for v in &t.values {
                let h = v.text.trim();
                if h.is_empty() || h.contains(char::is_whitespace) {
                    return Err(err(v.span, "host: expected a host like example.com"));
                }
                if h.contains('*') {
                    push_unique(&mut out.host_globs, h.to_owned());
                } else {
                    push_unique(&mut out.hosts, h.to_owned());
                }
            }
        }
        Field::Port => {
            for v in &t.values {
                let r = port_range(t.cmp, &v.text).ok_or_else(|| {
                    err(
                        v.span,
                        "port: expected a port like 443, 8000..8999 or >1024",
                    )
                })?;
                push_unique(&mut out.ports, r);
            }
        }
        Field::Path => {
            no_cmp(t)?;
            let v = one(t)?;
            if !v.text.starts_with('/') {
                return Err(err(v.span, "path: expected a path starting with /"));
            }
            out.path = Some(v.text.clone());
        }
        Field::Method => {
            no_cmp(t)?;
            for v in &t.values {
                if v.text.is_empty() || v.text.contains(char::is_whitespace) {
                    return Err(err(v.span, "method: expected a method like GET"));
                }
                // `method:=get` is exact (a method is case-sensitive; a
                // Map row hands it on as sent, EG5); `method:get` reads
                // as `GET`.
                let m = if t.cmp == Some(Cmp::Eq) {
                    v.text.clone()
                } else {
                    v.text.to_ascii_uppercase()
                };
                push_unique(&mut out.methods, m);
            }
        }
        Field::Status => {
            for v in &t.values {
                let (cmp, text) = item_cmp(t.cmp, &v.text);
                let r = match cmp {
                    None => status_range(text),
                    cmp => text
                        .parse::<u16>()
                        .ok()
                        .filter(|n| *n <= 999)
                        .and_then(|n| compared(cmp, n, 999)),
                };
                let r =
                    r.ok_or_else(|| err(v.span, "status: expected 404, 4xx, 400..499 or >=500"))?;
                push_unique(&mut out.status, r);
            }
        }
        Field::Mime => {
            no_cmp(t)?;
            for v in &t.values {
                let kinds = mime_kinds(&v.text).ok_or_else(|| {
                    err(
                        v.span,
                        "mime: expected html, json, script, xml, css, text, image, binary, \
                         form, font, media or empty",
                    )
                })?;
                for k in kinds {
                    push_unique(&mut out.mime, k);
                }
            }
        }
        Field::Source => {
            no_cmp(t)?;
            for v in &t.values {
                if v.text.is_empty() {
                    return Err(err(v.span, "source: expected a tool like recast"));
                }
                push_unique(&mut out.sources, source(&v.text));
            }
        }
        Field::Scan => {
            no_cmp(t)?;
            let v = one(t)?;
            let id = ScanId::parse(&v.text)
                .ok_or_else(|| err(v.span, "scan: expected a scan id like q-…"))?;
            out.session = Some(id.session());
        }
        Field::Mark => {
            no_cmp(t)?;
            for v in &t.values {
                if let Some(on) = flag(&v.text) {
                    // `mark:yes,red` would be both a flag and a colour.
                    one(t)?;
                    out.marked = Some(on);
                    continue;
                }
                let h = Highlight::from_db(&v.text.to_ascii_lowercase()).ok_or_else(|| {
                    err(
                        v.span,
                        "mark: expected yes, no or a colour (red, orange, yellow, green, cyan, \
                         blue, pink, magenta, gray)",
                    )
                })?;
                push_unique(&mut out.highlights, h);
            }
        }
        Field::Tag => {
            no_cmp(t)?;
            for v in &t.values {
                let tag = crate::tag::normalise(&v.text).map_err(|_| {
                    err(v.span, "tag: expected a tag like idor or \"pdf generator\"")
                })?;
                push_unique(&mut out.tags, tag);
            }
        }
        Field::Scope | Field::Params | Field::Static | Field::Assets | Field::Note => {
            no_cmp(t)?;
            let v = one(t)?;
            let on = flag(&v.text)
                .ok_or_else(|| err(v.span, format!("{name}: expected yes or no")))?
                ^ negated;
            match t.field {
                Field::Scope => out.scope = Some(on),
                Field::Params => out.params = Some(on),
                Field::Static => out.hide_static = on,
                Field::Note => out.noted = Some(on),
                _ => out.assets = Some(on),
            }
        }
        Field::Since => {
            no_cmp(t)?;
            let v = one(t)?;
            let d = parse_duration(&v.text)
                .ok_or_else(|| err(v.span, "since: expected a time like 30s, 5m, 2h or 1d"))?;
            out.since = Some(d);
        }
        Field::Last => {
            no_cmp(t)?;
            let v = one(t)?;
            let n = v
                .text
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=MAX_LAST).contains(n))
                .ok_or_else(|| err(v.span, "last: expected a count like 500 (1 to 1000000)"))?;
            out.last = Some(n);
        }
    }
    Ok(())
}
