//! The setup's forms: a point with its payloads, the attack, the checks
//! and the options, each a list of rows built from the tab's
//! [`AttackSetup`] each time, one selected, edited in place.
//!
//! A row is a [`Field`] plus its label and value. What a key does depends
//! only on the field:
//!
//! | Input | Does |
//! |---|---|
//! | `Enter`, `Space`, double click | toggles a checkbox, cycles a choice, or opens the value for editing |
//! | `←` / `→` | cycles a choice (attack, encoding, type, base, rule kind, grep kind) |
//! | `Del`, `Backspace` | removes a list item, rule or grep rule |
//! | `Shift+↑` / `Shift+↓` | moves a processing rule |
//! | paste on a list row | adds one item per line |
//!
//! Editing opens a one-line field in the row (`[text_input]`): `Enter`
//! commits (a parse error keeps it open and says why), `Esc` cancels.

use hexe_core::insertion::InsertionPoints;
use hexe_core::recast::RedirectPolicy;
use hexe_core::ritual::{
    ExtractRule, GrepExtract, GrepMatch, MatchKind, OracleData, DEFAULT_EXTRACT_LEN,
    MAX_CONCURRENCY,
};
use hexe_core::send::Throttle;

use crate::engine::OracleBlock;

use super::setup::{
    base_label, case_label, cycle, ms_label, parse_ms, plural, rule_label, thousands, AttackSetup,
    FileCheck, RuleKind, SetKind, SetSetup, BASES, CASE_MODES, MAX_LIST_ITEMS, MAX_ORACLE_COUNT,
};
use crate::tools::proxy::columns::clean;

/// Longest value text shown for list items and patterns (chars).
const VALUE_CHARS: usize = 200;

/// One editable thing in a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Not selectable: a section header or a note.
    Note,
    // ---- The attack ----
    /// How payloads are distributed over the points.
    Attack,
    /// The encoding of every point at once.
    EncodeAll,
    /// Mark every parameter.
    Auto,
    /// Mark every parameter and header value.
    AutoHeaders,
    /// Remove every point.
    PointsClear,
    // ---- A point and its payloads ----
    /// The point's payload encoding.
    Encode,
    /// The set's payload type.
    Type,
    /// A list item.
    Item(usize),
    /// Add a list item.
    ItemAdd,
    /// Remove every list item.
    ItemsClear,
    /// Wordlist path.
    Path,
    /// Numbers: from.
    From,
    /// Numbers: to.
    To,
    /// Numbers: step.
    Step,
    /// Numbers: base.
    Base,
    /// Numbers: minimum digits.
    Digits,
    /// Case modification: one mode on or off.
    Mode(usize),
    /// Character blocks: base string.
    Block,
    /// Character blocks: shortest.
    BlockMin,
    /// Character blocks: longest.
    BlockMax,
    /// Character blocks: step.
    BlockStep,
    /// Null payloads: count.
    Nulls,
    /// Oracle payloads: count.
    OracleCount,
    /// Oracle payloads: custom data off or the request number.
    OracleData,
    /// A processing rule.
    Rule(usize),
    /// Add a processing rule of the shown kind.
    RuleAdd,
    // ---- Options ----
    /// Requests in flight.
    Concurrency,
    /// Base inter-request delay (RT1).
    Delay,
    /// Random jitter added to the base delay (RT1); `0` is a fixed delay.
    Jitter,
    /// Per-attempt timeout.
    Timeout,
    /// Retries after network failures.
    Retries,
    /// Pause before a retry.
    RetryDelay,
    /// Retry non-idempotent requests too.
    RetryUnsafe,
    /// Redirect policy.
    Redirects,
    /// To the scope rules, which decide where `in scope` follows.
    ScopeRules,
    /// Most redirects per request.
    MaxRedirects,
    /// Rewrite Content-Length.
    ContentLength,
    /// Keep connections alive.
    Reuse,
    /// Send the unmodified request first (the baseline row, QC3).
    Baseline,
    /// Grep on the body only.
    BodyOnly,
    /// A grep-match rule.
    Match(usize),
    /// Add a grep-match rule.
    MatchAdd,
    /// A grep-extract rule.
    Extract(usize),
    /// Add a grep-extract rule.
    ExtractAdd,
}

/// How a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A section header.
    Header,
    /// An ordinary row.
    Normal,
    /// A muted explanation.
    Muted,
    /// A warning (`warn`).
    Warn,
    /// A problem (`danger`).
    Danger,
    /// A muted note whose `{action.id}` placeholders are filled with live
    /// key labels when drawn (a static template, never traffic).
    Keys,
}

/// One form row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it edits.
    pub field: Field,
    /// Left column.
    pub label: String,
    /// Right column (already safe to draw).
    pub value: String,
    /// Style.
    pub look: Look,
    /// The value is a `‹ … ›` stepper: `←`/`→`, a click on its `‹`/`›` and
    /// `FormStep` cycle it. Set here, where the `‹ … ›` is written, never
    /// inferred from the glyphs in the value — a payload or a grep pattern
    /// a target reflected may itself contain `‹`/`›` (rule 12).
    pub stepped: bool,
}

impl Row {
    fn new(field: Field, label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            field,
            label: label.into(),
            value: value.into(),
            look: Look::Normal,
            stepped: false,
        }
    }

    /// A row whose value is a `‹ … ›` stepper (see [`Row::stepped`]). Built
    /// at the one place the value is wrapped, so the affordance and the
    /// flag can never disagree.
    fn stepper(field: Field, label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            stepped: true,
            ..Self::new(field, label, value)
        }
    }

    fn header(text: &str) -> Self {
        Self {
            field: Field::Note,
            label: text.to_owned(),
            value: String::new(),
            look: Look::Header,
            stepped: false,
        }
    }

    fn note(text: impl Into<String>, look: Look) -> Self {
        Self {
            field: Field::Note,
            label: String::new(),
            value: text.into(),
            look,
            stepped: false,
        }
    }

    /// True if the row can be selected.
    pub fn selectable(&self) -> bool {
        self.field != Field::Note
    }
}

/// Selection, scroll and the open field of one form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormState {
    /// Selected row index.
    pub selected: usize,
    /// First row on screen.
    pub offset: usize,
    /// The field being edited and its text.
    pub edit: Option<(Field, crate::tools::recast::input::LineInput)>,
}

impl FormState {
    /// Keeps the selection on a selectable row of `rows` (the nearest one
    /// at or after it, else before it) and visible in `page` rows.
    pub fn clamp(&mut self, rows: &[Row], page: usize) {
        let n = rows.len();
        if n == 0 {
            self.selected = 0;
            self.offset = 0;
            return;
        }
        let at = self.selected.min(n - 1);
        let ok = |i: &usize| rows.get(*i).is_some_and(Row::selectable);
        self.selected = (at..n)
            .find(ok)
            .or_else(|| (0..at).rev().find(ok))
            .unwrap_or(0);
        self.reveal(page, n);
    }

    /// Moves to the `delta`-th selectable row from the selection.
    pub fn step(&mut self, rows: &[Row], delta: i64, page: usize) {
        let selectable: Vec<usize> = (0..rows.len())
            .filter(|i| rows.get(*i).is_some_and(Row::selectable))
            .collect();
        if selectable.is_empty() {
            return;
        }
        let cur = selectable
            .iter()
            .position(|i| *i >= self.selected)
            .unwrap_or(selectable.len() - 1);
        let cur = i64::try_from(cur).unwrap_or(0);
        let max = i64::try_from(selectable.len() - 1).unwrap_or(0);
        let next = usize::try_from(cur.saturating_add(delta).clamp(0, max)).unwrap_or(0);
        self.selected = selectable.get(next).copied().unwrap_or(0);
        self.reveal(page, rows.len());
    }

    fn reveal(&mut self, page: usize, n: usize) {
        let page = page.max(1);
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + page {
            self.offset = self.selected + 1 - page;
        }
        self.offset = self.offset.min(n.saturating_sub(page));
    }

    /// The selected row's field.
    pub fn field(&self, rows: &[Row]) -> Field {
        rows.get(self.selected).map_or(Field::Note, |r| r.field)
    }
}

/// Text for a payload or pattern in a value column.
fn shown(bytes: &[u8]) -> String {
    let text: String = String::from_utf8_lossy(bytes)
        .chars()
        .take(VALUE_CHARS)
        .collect();
    clean(&text)
}

fn checkbox(on: bool) -> &'static str {
    if on {
        "[x]"
    } else {
        "[ ]"
    }
}

/// What a form needs to know besides the setup.
#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    /// The tab's insertion points.
    pub points: &'a InsertionPoints,
    /// The template's bytes (a point's line).
    pub template: &'a [u8],
    /// The point shown.
    pub point: usize,
    /// Its payload set.
    pub set: usize,
    /// What its first payloads go in as, after the rules and the encoding.
    pub preview: &'a str,
    /// The last problem with a point.
    pub error: Option<&'a str>,
    /// The kind `+ Add rule` adds.
    pub rule_kind: RuleKind,
    /// Why Oracle payloads cannot be used now (off, no consent,
    /// starting, no client); `None` when they can.
    pub oracle_block: Option<&'a OracleBlock>,
    /// An Oracle caveat that does not block (server unreachable).
    pub oracle_warn: Option<&'a str>,
}

/// The custom-data choice's label.
fn oracle_data_label(d: OracleData) -> &'static str {
    match d {
        OracleData::None => "off",
        OracleData::RequestNumber => "request number",
    }
}

/// A blank row between two blocks of a form.
fn gap() -> Row {
    Row::note("", Look::Muted)
}

/// A fact with a label, not selectable.
fn fact(label: &str, value: impl Into<String>, look: Look) -> Row {
    Row {
        label: label.to_owned(),
        ..Row::note(value, look)
    }
}

/// The 1-based line of the template that `at` is on.
fn line_of(template: &[u8], at: usize) -> usize {
    let head = template.get(..at.min(template.len())).unwrap_or_default();
    head.iter().filter(|b| **b == b'\n').count() + 1
}

/// The attack form's rows: how payloads are distributed, and what applies
/// to every point.
pub fn attack_rows(setup: &AttackSetup, cx: Ctx) -> Vec<Row> {
    use hexe_core::ritual::AttackType as A;
    let n = cx.points.len();
    let mut rows = Vec::new();
    if let Some(e) = cx.error {
        rows.push(Row::note(clean(e), Look::Danger));
    }
    rows.push(Row::stepper(
        Field::Attack,
        "Type",
        format!("‹ {} ›", setup.attack_type.label()),
    ));
    rows.push(Row::note(
        match setup.attack_type {
            A::Single => "One list · each point in turn, the others unchanged",
            A::Mirror => "One list · the same payload at every point",
            A::Paired => "A list for each point · first with first, second with second",
            A::Combinations => "A list for each point · every combination",
        },
        Look::Muted,
    ));
    rows.push(gap());
    let all = super::encode_all(cx.points);
    match all.fixed_why() {
        None => rows.push(Row::stepper(
            Field::EncodeAll,
            "Encode all",
            format!("‹ {} ›", all.label()),
        )),
        Some(why) => {
            rows.push(Row::new(Field::EncodeAll, "Encode all", all.label()));
            rows.push(Row::note(why, Look::Muted));
        }
    }
    rows.push(gap());
    rows.push(Row::new(
        Field::Auto,
        "Points",
        "+ Auto points · every parameter",
    ));
    rows.push(Row::new(
        Field::AutoHeaders,
        "",
        "+ Auto points · header values too",
    ));
    if n > 0 {
        rows.push(Row::new(
            Field::PointsClear,
            "",
            format!("✕ Clear {}", plural(n as u64, "point")),
        ));
    }
    rows.push(gap());
    requests(&mut rows, setup, cx);
    rows
}

/// How many requests, and what keeps them from being sent.
fn requests(rows: &mut Vec<Row>, setup: &AttackSetup, cx: Ctx) {
    let n = cx.points.len();
    rows.push(fact("Sends", setup.estimate(n).label(), Look::Normal));
    for (i, s) in setup.used_sets(n).iter().enumerate() {
        let problem = match (s.kind, cx.oracle_block) {
            (SetKind::Oracle, Some(why)) => Some(why.reason()),
            _ => s.problem(),
        };
        if let Some(p) = problem {
            // By number, as the outline counts: the name is the target's text.
            let whose = if setup.sets_needed(n) > 1 {
                format!("Point {}", i + 1)
            } else {
                "Payloads".to_owned()
            };
            rows.push(Row::note(format!("{whose}: {}", clean(&p)), Look::Danger));
        }
    }
}

/// The rows of a point: where it is, how payloads are encoded there, the
/// payloads, the rules, and what goes in.
pub fn payload_rows(setup: &AttackSetup, cx: Ctx) -> Vec<Row> {
    let mut rows = Vec::new();
    let n_points = cx.points.len();
    let need = setup.sets_needed(n_points);
    let empty = SetSetup::default();
    let set = setup.sets.get(cx.set).unwrap_or(&empty);
    if let Some(e) = cx.error {
        rows.push(Row::note(clean(e), Look::Danger));
    }
    if let Some(p) = cx.points.get(cx.point) {
        use crate::tools::insertion::inside;
        let line = line_of(cx.template, p.span.start);
        if inside::is_layered(p) {
            // SC7 §5: a layered point's chain is fixed. The context stays on
            // `Place` and the chain gets its own `Encode` row (no step marks),
            // so the narrow form cuts neither
            // (adding_a_layered_point_replaces_the_carrier_in_one_undo_step).
            rows.push(fact(
                "Place",
                format!("{} · line {line}", p.context.taxonomy()),
                Look::Normal,
            ));
            rows.push(fact(
                "Encode",
                format!("{} (fixed)", inside::layer_words(p).join("›")),
                Look::Muted,
            ));
        } else {
            let (_, place, encoding) = super::point_parts(p);
            rows.push(fact(
                "Place",
                format!("{place} · line {line}"),
                Look::Normal,
            ));
            if let Some(e) = encoding {
                rows.push(Row::stepper(Field::Encode, "Encode", format!("‹ {e} ›")));
            }
        }
        rows.push(gap());
    } else {
        rows.push(Row::note("No point yet", Look::Normal));
        rows.push(Row::note("Select text · {ritual.add_point}", Look::Keys));
        rows.push(Row::note("{ritual.auto_points} finds them", Look::Keys));
        rows.push(gap());
    }
    rows.push(Row::stepper(
        Field::Type,
        "Payloads",
        format!("‹ {} ›", set.kind.label()),
    ));
    if need == 1 && n_points > 1 {
        rows.push(Row::note(
            format!(
                "Shared by all {n_points} points ({})",
                setup.attack_type.label()
            ),
            Look::Muted,
        ));
    }
    match set.kind {
        SetKind::SimpleList | SetKind::CaseModification => {
            for (i, item) in set.items.iter().enumerate() {
                rows.push(Row::new(Field::Item(i), "", shown(item)));
            }
            rows.push(Row::new(
                Field::ItemAdd,
                "",
                "+ Add item · or paste lines here",
            ));
            if !set.items.is_empty() {
                rows.push(Row::new(
                    Field::ItemsClear,
                    "",
                    format!("✕ Clear {}", plural(set.items.len() as u64, "item")),
                ));
            }
            if set.kind == SetKind::CaseModification {
                for (i, m) in CASE_MODES.iter().enumerate() {
                    let on = set.modes.contains(m);
                    rows.push(Row::new(
                        Field::Mode(i),
                        if i == 0 { "Cases" } else { "" },
                        format!("{} {}", checkbox(on), case_label(*m)),
                    ));
                }
            }
        }
        SetKind::Wordlist => {
            let path = if set.path.trim().is_empty() {
                "(not set) · Enter sets it".to_owned()
            } else {
                clean(&set.path)
            };
            rows.push(Row::new(Field::Path, "File", path));
            match &set.file {
                FileCheck::Unchecked => {}
                FileCheck::Checking(_) => rows.push(Row::note("Checking the file…", Look::Muted)),
                FileCheck::Ok(n) => rows.push(Row::note(
                    format!("✓ Regular file, {} · streamed", plural(*n, "byte")),
                    Look::Muted,
                )),
                FileCheck::Bad(why) => {
                    rows.push(Row::note(format!("✗ {}", clean(why)), Look::Danger))
                }
            }
        }
        SetKind::Numbers => {
            let r = set.numbers;
            rows.push(Row::new(Field::From, "From", r.from.to_string()));
            rows.push(Row::new(Field::To, "To", r.to.to_string()));
            rows.push(Row::new(Field::Step, "Step", r.step.to_string()));
            rows.push(Row::stepper(
                Field::Base,
                "Base",
                format!("‹ {} ›", base_label(r.base)),
            ));
            rows.push(Row::new(
                Field::Digits,
                "Min digits",
                r.min_digits.to_string(),
            ));
        }
        SetKind::CharBlocks => {
            let (min, max, step) = set.block_lens;
            rows.push(Row::new(Field::Block, "Base string", clean(&set.block)));
            rows.push(Row::new(Field::BlockMin, "Min length", min.to_string()));
            rows.push(Row::new(Field::BlockMax, "Max length", max.to_string()));
            rows.push(Row::new(Field::BlockStep, "Step", step.to_string()));
        }
        SetKind::Null => rows.push(Row::new(Field::Nulls, "Count", set.nulls.to_string())),
        // QC1: a Quick Cast's raw bytes, shown read-only (the type picker
        // does not offer the kind, so there is nothing to edit).
        SetKind::Bytes => {
            let r = set.bytes;
            rows.push(Row::note(
                format!(
                    "Raw bytes 0x{:02x} – 0x{:02x}, step {} · one byte per payload",
                    r.from, r.to, r.step
                ),
                Look::Normal,
            ));
            rows.push(Row::note(
                "Set by Quick Cast · pick another type to edit",
                Look::Muted,
            ));
        }
        SetKind::Oracle => {
            rows.push(Row::new(
                Field::OracleCount,
                "Count",
                set.oracle_count.to_string(),
            ));
            rows.push(Row::stepper(
                Field::OracleData,
                "Custom data",
                format!("‹ {} ›", oracle_data_label(set.oracle_data)),
            ));
            rows.push(Row::note("A fresh payload for every request", Look::Muted));
            match (cx.oracle_block, cx.oracle_warn) {
                (Some(why), _) => {
                    rows.push(Row::note(
                        format!("✗ {}", clean(&why.reason())),
                        Look::Danger,
                    ));
                    rows.push(Row::note(why.next_step(), Look::Keys));
                }
                (None, Some(warn)) => {
                    rows.push(Row::note(format!("⚠ {}", clean(warn)), Look::Warn))
                }
                (None, None) => {}
            }
        }
    }
    rows.push(gap());
    for (i, rule) in set.rules.iter().enumerate() {
        let text = rule_label(rule)
            .chars()
            .take(VALUE_CHARS)
            .collect::<String>();
        rows.push(Row::new(
            Field::Rule(i),
            if i == 0 { "Then" } else { "" },
            clean(&text),
        ));
    }
    rows.push(Row::stepper(
        Field::RuleAdd,
        if set.rules.is_empty() { "Then" } else { "" },
        format!("+ ‹ {} ›", cx.rule_kind.label()),
    ));
    if !cx.preview.is_empty() {
        rows.push(gap());
        rows.push(fact("Goes in as", cx.preview, Look::Muted));
    }
    rows.push(gap());
    requests(&mut rows, setup, cx);
    rows
}

fn redirect_label(r: RedirectPolicy) -> &'static str {
    match r {
        RedirectPolicy::Never => "never",
        RedirectPolicy::SameOrigin => "same origin",
        RedirectPolicy::Always => "in scope",
    }
}

const REDIRECTS: [RedirectPolicy; 3] = [
    RedirectPolicy::Never,
    RedirectPolicy::SameOrigin,
    RedirectPolicy::Always,
];

fn match_label(m: &GrepMatch) -> String {
    let kind = match (m.kind, m.case_sensitive) {
        (MatchKind::Literal, false) => "text, any case",
        (MatchKind::Literal, true) => "text, exact case",
        (MatchKind::Regex, false) => "regex, any case",
        (MatchKind::Regex, true) => "regex, exact case",
    };
    format!("{} · {kind}", shown(m.pattern.as_bytes()))
}

fn extract_label(e: &GrepExtract) -> String {
    match &e.rule {
        ExtractRule::Regex { pattern, group, .. } => {
            format!("/{}/ group {group}", shown(pattern.as_bytes()))
        }
        ExtractRule::Between { start, end, .. } => format!(
            "between \"{}\" and \"{}\"",
            shown(start.as_bytes()),
            shown(end.as_bytes())
        ),
    }
}

/// The options form's rows.
pub fn option_rows(setup: &AttackSetup) -> Vec<Row> {
    let o = &setup.options;
    let mut rows = Vec::new();
    rows.push(Row::new(
        Field::Concurrency,
        "Concurrency",
        format!("{} at once", o.concurrency),
    ));
    rows.push(Row::new(Field::Delay, "Delay", ms_label(o.throttle.base())));
    rows.push(Row::new(
        Field::Jitter,
        "  jitter",
        ms_label(o.throttle.jitter()),
    ));
    if o.throttle.jitter_ms() == 0 {
        rows.push(Row::note("A fixed delay between requests", Look::Muted));
    } else {
        let (lo, hi) = o.throttle.bounds_ms();
        rows.push(Row::note(
            format!("Random · each wait {lo}–{hi} ms"),
            Look::Muted,
        ));
    }
    rows.push(Row::new(
        Field::Timeout,
        "Timeout",
        o.timeout.map_or_else(|| "none".to_owned(), ms_label),
    ));
    rows.push(Row::new(Field::Retries, "Retries", o.retries.to_string()));
    rows.push(Row::new(
        Field::RetryDelay,
        "Retry delay",
        ms_label(o.retry_delay),
    ));
    rows.push(Row::new(
        Field::RetryUnsafe,
        "",
        format!(
            "{} Also retry POST, PATCH, …",
            checkbox(o.retry_non_idempotent)
        ),
    ));
    if o.retry_non_idempotent {
        rows.push(Row::note(
            "⚠ The server may act on a request twice",
            Look::Danger,
        ));
    } else {
        rows.push(Row::note(
            "Only GET, HEAD, PUT, DELETE… are resent after a send",
            Look::Muted,
        ));
    }
    rows.push(Row::stepper(
        Field::Redirects,
        "Redirects",
        format!("‹ {} ›", redirect_label(o.redirects)),
    ));
    match o.redirects {
        RedirectPolicy::Never => {}
        RedirectPolicy::SameOrigin => rows.push(Row::note(
            "Follows only the target's scheme, host and port",
            Look::Muted,
        )),
        RedirectPolicy::Always => {
            rows.push(Row::note(
                "Follows what the project scope allows · every hop checked",
                Look::Muted,
            ));
            rows.push(Row::new(Field::ScopeRules, "", "Show scope rules"));
        }
    }
    if o.redirects != RedirectPolicy::Never {
        rows.push(Row::new(
            Field::MaxRedirects,
            "  at most",
            o.max_redirects.to_string(),
        ));
    }
    rows.push(Row::new(
        Field::ContentLength,
        "",
        format!(
            "{} Fix Content-Length per payload",
            checkbox(o.update_content_length)
        ),
    ));
    rows.push(Row::new(
        Field::Reuse,
        "",
        format!("{} Keep connections alive", checkbox(o.reuse_connections)),
    ));
    rows.push(Row::new(
        Field::Baseline,
        "",
        format!(
            "{} Send the unmodified request first (baseline)",
            checkbox(o.baseline)
        ),
    ));
    rows
}

/// The checks form's rows: what each response is searched for.
pub fn check_rows(setup: &AttackSetup) -> Vec<Row> {
    let mut rows = Vec::new();
    rows.push(Row::header("Grep · match"));
    for (i, m) in setup.grep_match.iter().enumerate() {
        rows.push(Row::new(
            Field::Match(i),
            format!("  {}", i + 1),
            match_label(m),
        ));
    }
    rows.push(Row::new(
        Field::MatchAdd,
        "",
        "+ Add match · /regex/ or text",
    ));
    rows.push(Row::new(
        Field::BodyOnly,
        "",
        format!("{} Body only", checkbox(setup.grep_body_only)),
    ));
    rows.push(Row::header("Grep · extract"));
    for (i, e) in setup.grep_extract.iter().enumerate() {
        rows.push(Row::new(
            Field::Extract(i),
            format!("  {}", i + 1),
            extract_label(e),
        ));
    }
    rows.push(Row::new(
        Field::ExtractAdd,
        "",
        "+ Add extract · start|end or /regex/",
    ));
    rows
}

/// What activating a field asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    /// Changed in place.
    Done,
    /// Open the field with this text.
    Edit(String),
    /// Nothing to do here.
    Nothing,
}

/// Mutable access a form action needs.
#[derive(Debug)]
pub struct Form<'a> {
    /// The setup being edited.
    pub setup: &'a mut AttackSetup,
    /// The payload set shown in Payloads.
    pub set: &'a mut usize,
    /// The kind `+ Add rule` adds.
    pub rule_kind: &'a mut RuleKind,
    /// Insertion points (they decide how many sets there are).
    pub points: usize,
}

impl Form<'_> {
    fn set_mut(&mut self) -> &mut SetSetup {
        self.setup.ensure_sets(self.points);
        let last = self.setup.sets.len().saturating_sub(1);
        let i = (*self.set).min(last);
        *self.set = i;
        if self.setup.sets.is_empty() {
            self.setup.sets.push(SetSetup::default());
        }
        let n = self.setup.sets.len();
        // Proven non-empty just above; `i < n`.
        &mut self.setup.sets[i.min(n - 1)]
    }

    /// Appends `rule` to the shown set's processing rules (the `Saved
    /// recipe` menu's rows, TX-T9).
    pub fn add_rule(&mut self, rule: hexe_core::ritual::ProcessingRule) {
        self.set_mut().rules.push(rule);
    }

    /// Enter / Space / double click on `field`.
    pub fn activate(&mut self, field: Field) -> Activation {
        let o = &mut self.setup.options;
        let edit = |s: String| Activation::Edit(s);
        match field {
            // The attack's and the point's own rows are the tool's
            // (`Ritual::own_field`): they change points, not the setup.
            Field::Note
            | Field::Attack
            | Field::EncodeAll
            | Field::Auto
            | Field::AutoHeaders
            | Field::PointsClear
            | Field::ScopeRules
            | Field::Encode => Activation::Nothing,
            Field::Type | Field::Base | Field::OracleData | Field::Redirects => {
                self.cycle(field, 1);
                Activation::Done
            }
            Field::RetryUnsafe => {
                o.retry_non_idempotent = !o.retry_non_idempotent;
                Activation::Done
            }
            Field::ContentLength => {
                o.update_content_length = !o.update_content_length;
                Activation::Done
            }
            Field::Reuse => {
                o.reuse_connections = !o.reuse_connections;
                Activation::Done
            }
            Field::Baseline => {
                o.baseline = !o.baseline;
                Activation::Done
            }
            Field::BodyOnly => {
                self.setup.grep_body_only = !self.setup.grep_body_only;
                Activation::Done
            }
            Field::Mode(i) => {
                let Some(m) = CASE_MODES.get(i).copied() else {
                    return Activation::Nothing;
                };
                let set = self.set_mut();
                match set.modes.iter().position(|x| *x == m) {
                    Some(p) => {
                        set.modes.remove(p);
                    }
                    None => {
                        // Keep display order.
                        set.modes.push(m);
                        set.modes
                            .sort_by_key(|x| CASE_MODES.iter().position(|y| y == x));
                    }
                }
                Activation::Done
            }
            Field::ItemsClear => {
                self.set_mut().items.clear();
                Activation::Done
            }
            Field::Item(i) => {
                let text = self
                    .set_mut()
                    .items
                    .get(i)
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default();
                edit(text)
            }
            Field::ItemAdd | Field::MatchAdd | Field::ExtractAdd => edit(String::new()),
            Field::RuleAdd => match self.rule_kind.prompt() {
                Some(_) => edit(String::new()),
                None => {
                    let kind = *self.rule_kind;
                    if let Ok(rule) = kind.rule("") {
                        self.set_mut().rules.push(rule);
                    }
                    Activation::Done
                }
            },
            Field::Rule(_) | Field::Match(_) | Field::Extract(_) => Activation::Nothing,
            Field::Path => edit(self.set_mut().path.clone()),
            Field::From => edit(self.set_mut().numbers.from.to_string()),
            Field::To => edit(self.set_mut().numbers.to.to_string()),
            Field::Step => edit(self.set_mut().numbers.step.to_string()),
            Field::Digits => edit(self.set_mut().numbers.min_digits.to_string()),
            Field::Block => edit(self.set_mut().block.clone()),
            Field::BlockMin => edit(self.set_mut().block_lens.0.to_string()),
            Field::BlockMax => edit(self.set_mut().block_lens.1.to_string()),
            Field::BlockStep => edit(self.set_mut().block_lens.2.to_string()),
            Field::Nulls => edit(self.set_mut().nulls.to_string()),
            Field::OracleCount => edit(self.set_mut().oracle_count.to_string()),
            Field::Concurrency => edit(o.concurrency.to_string()),
            Field::Delay => edit(o.throttle.base_ms().to_string()),
            Field::Jitter => edit(o.throttle.jitter_ms().to_string()),
            Field::Timeout => edit(o.timeout.map_or(0, |d| d.as_millis()).to_string()),
            Field::Retries => edit(o.retries.to_string()),
            Field::RetryDelay => edit(o.retry_delay.as_millis().to_string()),
            Field::MaxRedirects => edit(o.max_redirects.to_string()),
        }
    }

    /// ← / → on `field`; false if it is not a choice.
    pub fn cycle(&mut self, field: Field, delta: i32) -> bool {
        match field {
            Field::Type => {
                let set = self.set_mut();
                set.kind = set.kind.step(delta);
            }
            Field::Base => {
                let set = self.set_mut();
                set.numbers.base = cycle(&BASES, set.numbers.base, delta);
            }
            Field::OracleData => {
                let set = self.set_mut();
                set.oracle_data = cycle(
                    &[OracleData::None, OracleData::RequestNumber],
                    set.oracle_data,
                    delta,
                );
            }
            Field::RuleAdd => *self.rule_kind = self.rule_kind.step(delta),
            Field::Redirects => {
                let o = &mut self.setup.options;
                o.redirects = cycle(&REDIRECTS, o.redirects, delta);
            }
            Field::Match(i) => {
                let Some(m) = self.setup.grep_match.get_mut(i) else {
                    return false;
                };
                let all = [
                    (MatchKind::Literal, false),
                    (MatchKind::Literal, true),
                    (MatchKind::Regex, false),
                    (MatchKind::Regex, true),
                ];
                let (k, c) = cycle(&all, (m.kind, m.case_sensitive), delta);
                m.kind = k;
                m.case_sensitive = c;
            }
            Field::RetryUnsafe
            | Field::ContentLength
            | Field::Reuse
            | Field::Baseline
            | Field::BodyOnly
            | Field::Mode(_) => {
                self.activate(field);
            }
            _ => return false,
        }
        true
    }

    /// Del on `field`; false if there is nothing to remove there.
    pub fn delete(&mut self, field: Field) -> bool {
        match field {
            Field::Item(i) => {
                let set = self.set_mut();
                (i < set.items.len()).then(|| set.items.remove(i)).is_some()
            }
            Field::Rule(i) => {
                let set = self.set_mut();
                (i < set.rules.len()).then(|| set.rules.remove(i)).is_some()
            }
            Field::Match(i) => {
                let v = &mut self.setup.grep_match;
                (i < v.len()).then(|| v.remove(i)).is_some()
            }
            Field::Extract(i) => {
                let v = &mut self.setup.grep_extract;
                (i < v.len()).then(|| v.remove(i)).is_some()
            }
            _ => false,
        }
    }

    /// Shift+↑/↓ on a rule: moves it; returns its new field.
    pub fn reorder(&mut self, field: Field, delta: i64) -> Option<Field> {
        let Field::Rule(i) = field else {
            return None;
        };
        let rules = &mut self.set_mut().rules;
        let j = usize::try_from(i64::try_from(i).ok()?.checked_add(delta)?).ok()?;
        if i >= rules.len() || j >= rules.len() {
            return None;
        }
        rules.swap(i, j);
        Some(Field::Rule(j))
    }

    /// Adds one item per line of `text` to the shown list; how many.
    pub fn paste_items(&mut self, text: &str) -> usize {
        self.insert_items(usize::MAX, &paste_lines(text))
    }

    /// Inserts `lines` as items at index `at` of the shown list (clamped
    /// to its end), up to [`MAX_LIST_ITEMS`]; how many went in. Zero on a
    /// payload type that has no item list.
    pub fn insert_items(&mut self, at: usize, lines: &[&str]) -> usize {
        let set = self.set_mut();
        if !matches!(set.kind, SetKind::SimpleList | SetKind::CaseModification) {
            return 0;
        }
        let room = MAX_LIST_ITEMS.saturating_sub(set.items.len());
        let at = at.min(set.items.len());
        let new: Vec<Vec<u8>> = lines
            .iter()
            .take(room)
            .map(|l| l.as_bytes().to_vec())
            .collect();
        let n = new.len();
        set.items.splice(at..at, new);
        n
    }

    /// Commits `text` typed into `field`. `Err` keeps the field open.
    pub fn commit(&mut self, field: Field, text: &str) -> Result<(), String> {
        let num = |what: &str| -> Result<u64, String> {
            let t = text.trim();
            t.parse::<u64>().map_err(|_| {
                // CQ-7: a whole number that does not fit says so, with the
                // maximum, instead of "must be a whole number".
                if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
                    format!("Too large · max {}", thousands(u64::MAX))
                } else {
                    format!("{what} must be a whole number")
                }
            })
        };
        let small = |what: &str| -> Result<usize, String> {
            num(what).and_then(|n| usize::try_from(n).map_err(|_| format!("{what} is too large")))
        };
        match field {
            Field::Item(i) => {
                if let Some(item) = self.set_mut().items.get_mut(i) {
                    *item = text.as_bytes().to_vec();
                }
            }
            Field::ItemAdd => {
                let set = self.set_mut();
                if set.items.len() >= MAX_LIST_ITEMS {
                    return Err("The list is full · use a wordlist file".to_owned());
                }
                set.items.push(text.as_bytes().to_vec());
            }
            Field::Path => {
                let set = self.set_mut();
                set.path = text.trim().to_owned();
                set.file = FileCheck::Unchecked;
            }
            Field::From | Field::To => {
                let v = parse_whole(text.trim())?;
                let r = &mut self.set_mut().numbers;
                if field == Field::From {
                    r.from = v;
                } else {
                    r.to = v;
                }
            }
            Field::Step => {
                // QA-CQ1-T3: a negative step is a whole number, just not
                // a usable one; say what 0 says.
                let t = text.trim();
                if t.strip_prefix('-')
                    .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                {
                    return Err("Step must be at least 1".to_owned());
                }
                let v = num("Step")?;
                if v == 0 {
                    return Err("Step must be at least 1".to_owned());
                }
                self.set_mut().numbers.step = v;
            }
            Field::Digits => {
                let v = small("Min digits")?;
                if v > 64 {
                    return Err("At most 64 digits".to_owned());
                }
                self.set_mut().numbers.min_digits = v;
            }
            Field::Block => {
                if text.is_empty() {
                    return Err("The base string is empty".to_owned());
                }
                self.set_mut().block = text.to_owned();
            }
            Field::BlockMin => self.set_mut().block_lens.0 = small("Min length")?,
            Field::BlockMax => self.set_mut().block_lens.1 = small("Max length")?,
            Field::BlockStep => {
                let v = small("Step")?;
                if v == 0 {
                    return Err("Step must be at least 1".to_owned());
                }
                self.set_mut().block_lens.2 = v;
            }
            Field::Nulls => self.set_mut().nulls = num("Count")?,
            Field::OracleCount => {
                let v = num("Count")?;
                if v > MAX_ORACLE_COUNT {
                    return Err(format!(
                        "At most {} · each records a payload",
                        thousands(MAX_ORACLE_COUNT)
                    ));
                }
                self.set_mut().oracle_count = v;
            }
            Field::RuleAdd => {
                let rule = self.rule_kind.rule(text)?;
                self.set_mut().rules.push(rule);
            }
            Field::Concurrency => {
                let v = small("Concurrency")?;
                if !(1..=MAX_CONCURRENCY).contains(&v) {
                    return Err(format!("Between 1 and {MAX_CONCURRENCY}"));
                }
                self.setup.options.concurrency = v;
            }
            Field::Delay => {
                let ms = u64::try_from(parse_ms(text)?.as_millis()).unwrap_or(u64::MAX);
                let o = &mut self.setup.options;
                o.throttle = Throttle::new(ms, o.throttle.jitter_ms());
            }
            Field::Jitter => {
                let ms = u64::try_from(parse_ms(text)?.as_millis()).unwrap_or(u64::MAX);
                let o = &mut self.setup.options;
                o.throttle = Throttle::new(o.throttle.base_ms(), ms);
            }
            Field::Timeout => {
                let d = parse_ms(text)?;
                self.setup.options.timeout = (!d.is_zero()).then_some(d);
            }
            Field::Retries => {
                let v = num("Retries")?;
                self.setup.options.retries =
                    u32::try_from(v).map_err(|_| "Too many retries".to_owned())?;
            }
            Field::RetryDelay => self.setup.options.retry_delay = parse_ms(text)?,
            Field::MaxRedirects => {
                let v = num("Redirects")?;
                self.setup.options.max_redirects =
                    u32::try_from(v.min(50)).map_err(|_| "Too many".to_owned())?;
            }
            Field::MatchAdd => self.setup.grep_match.push(parse_match(text)?),
            Field::ExtractAdd => self.setup.grep_extract.push(parse_extract(text)?),
            _ => {}
        }
        Ok(())
    }
}

/// `/regex/` or literal text (case-insensitive by default).
fn parse_match(text: &str) -> Result<GrepMatch, String> {
    if text.is_empty() {
        return Err("Type the text to look for".to_owned());
    }
    match text
        .strip_prefix('/')
        .and_then(|t| t.strip_suffix('/'))
        .filter(|t| !t.is_empty())
    {
        Some(re) => Ok(GrepMatch::regex(re)),
        None => Ok(GrepMatch::literal(text)),
    }
}

/// `/regex/` (group 1 if the regex has one, else the whole match) or
/// `start|end` delimiters.
fn parse_extract(text: &str) -> Result<GrepExtract, String> {
    if let Some(re) = text
        .strip_prefix('/')
        .and_then(|t| t.strip_suffix('/'))
        .filter(|t| !t.is_empty())
    {
        let group = usize::from(re.contains('(') && !re.contains("(?"));
        return Ok(GrepExtract::regex(re, group));
    }
    match text.split_once('|') {
        Some((start, end)) if !start.is_empty() && !end.is_empty() => {
            let mut e = GrepExtract::between(start, end);
            e.max_len = DEFAULT_EXTRACT_LEN;
            Ok(e)
        }
        _ => Err("Write start|end or /regex/".to_owned()),
    }
}

/// A From / To value (CQ-7). A whole number outside `i64` is not "not a
/// whole number": it is too large (or too small), and the message names
/// the limit.
fn parse_whole(text: &str) -> Result<i64, String> {
    if let Ok(v) = text.parse::<i64>() {
        return Ok(v);
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err("Must be a whole number".to_owned());
    }
    Err(if negative {
        format!("Too small · min -{}", thousands(i64::MIN.unsigned_abs()))
    } else {
        format!("Too large · max {}", thousands(i64::MAX.unsigned_abs()))
    })
}

/// The non-empty lines of a pasted `text`: what a paste into an item list
/// turns into, one item each. `\n`, `\r\n` and a bare `\r` all end a line
/// (QA-2905: xterm and others send a pasted newline as CR), so no item
/// ever holds a line break.
pub fn paste_lines(text: &str) -> Vec<&str> {
    text.split(['\n', '\r']).filter(|l| !l.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::ritual::AttackType;

    fn form<'a>(
        setup: &'a mut AttackSetup,
        set: &'a mut usize,
        kind: &'a mut RuleKind,
    ) -> Form<'a> {
        Form {
            setup,
            set,
            rule_kind: kind,
            points: 2,
        }
    }

    /// QA-2905: LF, CRLF and bare CR end a line alike; blank lines give
    /// no item and no item keeps a CR.
    #[test]
    fn a_paste_splits_on_lf_crlf_and_bare_cr_alike() {
        assert_eq!(paste_lines("a\nb\nc"), ["a", "b", "c"]);
        assert_eq!(paste_lines("a\r\nb\r\nc\r\n"), ["a", "b", "c"]);
        assert_eq!(paste_lines("cr1\rcr2\rcr3"), ["cr1", "cr2", "cr3"]);
        assert_eq!(
            paste_lines("a\rb\nc\r\nd\n\r\n\re\r"),
            ["a", "b", "c", "d", "e"]
        );
        assert_eq!(paste_lines("one line"), ["one line"]);
        assert!(paste_lines("\r\n\r").is_empty());
        let (mut s, mut set, mut kind) = (AttackSetup::default(), 0, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        assert_eq!(f.paste_items("cr1\rcr2\rcr3"), 3);
    }

    /// CQ-7: a whole number that does not fit the field is "too large"
    /// (or "too small") with the limit, never "must be a whole number";
    /// only something that is not a whole number gets that.
    #[test]
    fn numbers_out_of_range_name_the_limit() {
        let (mut s, mut set, mut kind) = (AttackSetup::default(), 0, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        for field in [Field::From, Field::To] {
            assert_eq!(
                f.commit(field, "99999999999999999999999"),
                Err("Too large · max 9,223,372,036,854,775,807".to_owned())
            );
            assert_eq!(
                f.commit(field, "9223372036854775808"),
                Err("Too large · max 9,223,372,036,854,775,807".to_owned())
            );
            assert_eq!(
                f.commit(field, "-9223372036854775809"),
                Err("Too small · min -9,223,372,036,854,775,808".to_owned())
            );
            for bad in ["", "abc", "1.5", "-", "+", "1e9", "12 3"] {
                assert_eq!(
                    f.commit(field, bad),
                    Err("Must be a whole number".to_owned()),
                    "{bad:?}"
                );
            }
            assert_eq!(f.commit(field, " 9223372036854775807 "), Ok(()));
            assert_eq!(f.commit(field, "-9223372036854775808"), Ok(()));
        }
        assert_eq!(
            f.commit(Field::Step, "99999999999999999999999"),
            Err("Too large · max 18,446,744,073,709,551,615".to_owned())
        );
        assert_eq!(
            f.commit(Field::Step, "x"),
            Err("Step must be a whole number".to_owned())
        );
        for low in ["0", "-1", "-99999999999999999999999"] {
            assert_eq!(
                f.commit(Field::Step, low),
                Err("Step must be at least 1".to_owned()),
                "{low}"
            );
        }
        // Every message fits a toast with its glyph (44 cells).
        for text in [
            "Too large · max 9,223,372,036,854,775,807",
            "Too small · min -9,223,372,036,854,775,808",
            "Too large · max 18,446,744,073,709,551,615",
        ] {
            assert!(text.chars().count() + 2 <= 44, "{text}");
        }
    }

    #[test]
    fn list_items_add_paste_edit_and_delete() {
        let (mut s, mut set, mut kind) = (AttackSetup::default(), 0, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        assert_eq!(f.activate(Field::ItemAdd), Activation::Edit(String::new()));
        assert_eq!(f.commit(Field::ItemAdd, "admin"), Ok(()));
        assert_eq!(f.paste_items("a\r\nb\n\nc\n"), 3);
        assert_eq!(f.activate(Field::Item(0)), Activation::Edit("admin".into()));
        assert_eq!(f.commit(Field::Item(0), "root"), Ok(()));
        assert!(f.delete(Field::Item(1)));
        assert!(!f.delete(Field::Item(9)));
        assert_eq!(
            s.sets[0].items,
            [b"root".to_vec(), b"b".to_vec(), b"c".to_vec()]
        );
    }

    #[test]
    fn rules_add_reorder_and_remove() {
        let (mut s, mut set, mut kind) = (AttackSetup::default(), 0, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        assert_eq!(f.activate(Field::RuleAdd), Activation::Edit(String::new()));
        assert_eq!(f.commit(Field::RuleAdd, "'"), Ok(()));
        assert!(f.cycle(Field::RuleAdd, -1), "wraps to the last kind");
        // TX-T9: the saved recipe is the last kind.
        assert_eq!(*f.rule_kind, RuleKind::Recipe);
        assert!(f.cycle(Field::RuleAdd, -1));
        assert_eq!(*f.rule_kind, RuleKind::Sha256);
        assert_eq!(f.activate(Field::RuleAdd), Activation::Done, "no value");
        assert_eq!(f.reorder(Field::Rule(1), -1), Some(Field::Rule(0)));
        assert_eq!(f.reorder(Field::Rule(0), -1), None);
        let labels: Vec<String> = s.sets[0].rules.iter().map(rule_label).collect();
        assert_eq!(labels, ["SHA-256 hash", "Add prefix \"'\""]);
    }

    #[test]
    fn the_type_steps_on_the_shown_set() {
        let mut s = AttackSetup {
            attack_type: AttackType::Combinations,
            ..AttackSetup::default()
        };
        s.ensure_sets(2);
        let (mut set, mut kind) = (1, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        assert!(f.cycle(Field::Type, 1));
        assert_eq!(s.sets[0].kind, SetKind::SimpleList);
        assert_eq!(s.sets[1].kind, SetKind::Wordlist);
    }

    fn cx<'a>(points: &'a InsertionPoints, raw: &'a [u8]) -> Ctx<'a> {
        Ctx {
            points,
            template: raw,
            point: 0,
            set: 0,
            preview: "",
            error: None,
            rule_kind: RuleKind::Prefix,
            oracle_block: None,
            oracle_warn: None,
        }
    }

    /// The attack form says what the type does, sets every point's
    /// encoding and holds the ways to find and clear points.
    #[test]
    fn the_attack_form_has_type_encoding_and_points() {
        let points = InsertionPoints::default();
        let rows = attack_rows(&AttackSetup::default(), cx(&points, b""));
        for f in [
            Field::Attack,
            Field::EncodeAll,
            Field::Auto,
            Field::AutoHeaders,
        ] {
            assert!(rows.iter().any(|r| r.field == f), "{f:?}");
        }
        assert!(
            rows.iter().all(|r| r.field != Field::PointsClear),
            "nothing to clear"
        );
        // Without a point the payloads can be written, and the form says
        // how to get one.
        let rows = payload_rows(&AttackSetup::default(), cx(&points, b""));
        assert!(rows.iter().any(|r| r.value.contains("{ritual.add_point}")));
        assert!(rows.iter().any(|r| r.field == Field::Type));
        assert!(rows.iter().all(|r| r.field != Field::Encode));
    }

    /// Rule 12 regression: a payload item whose text happens to carry
    /// `‹`/`›` is not a stepper, while a genuine `‹ … ›` choice is. The
    /// `stepped` flag is set where the value is wrapped, so reflected
    /// content can neither fake the affordance nor steal it.
    #[test]
    fn glyphs_in_content_do_not_make_a_stepper() {
        let points = InsertionPoints::default();
        let mut s = AttackSetup::default();
        s.ensure_sets(1);
        s.sets[0].kind = SetKind::SimpleList;
        s.sets[0].items = vec!["payload ‹x› here".as_bytes().to_vec()];
        let rows = payload_rows(&s, cx(&points, b""));
        let item = rows
            .iter()
            .find(|r| matches!(r.field, Field::Item(_)))
            .unwrap_or_else(|| panic!("no item row: {rows:?}"));
        assert!(
            item.value.contains('‹') && item.value.contains('›'),
            "the item keeps its glyphs: {:?}",
            item.value
        );
        assert!(!item.stepped, "a content item is not a stepper");
        let ty = rows
            .iter()
            .find(|r| r.field == Field::Type)
            .unwrap_or_else(|| panic!("no type row"));
        assert!(
            ty.stepped && ty.value.contains('‹'),
            "the type row is a stepper"
        );
    }

    #[test]
    fn a_byte_is_on_its_line() {
        let raw = b"GET / HTTP/1.1\r\nHost: a\r\n\r\nbody";
        assert_eq!(line_of(raw, 0), 1);
        assert_eq!(line_of(raw, 16), 2);
        assert_eq!(line_of(raw, raw.len()), 4);
        assert_eq!(line_of(raw, 10_000), 4, "past the end");
        assert_eq!(line_of(b"", 5), 1);
    }

    #[test]
    fn options_validate_input() {
        let (mut s, mut set, mut kind) = (AttackSetup::default(), 0, RuleKind::Prefix);
        let mut f = form(&mut s, &mut set, &mut kind);
        assert!(f.commit(Field::Concurrency, "0").is_err());
        assert!(f.commit(Field::Concurrency, "abc").is_err());
        assert_eq!(f.commit(Field::Concurrency, "2"), Ok(()));
        // RT1: Delay is the base, Jitter is the ±; each a plain ms field.
        assert_eq!(f.commit(Field::Delay, "250"), Ok(()));
        assert_eq!(f.commit(Field::Jitter, "40"), Ok(()));
        assert!(f.commit(Field::Delay, "nope").is_err());
        assert_eq!(f.commit(Field::Timeout, "0"), Ok(()));
        assert_eq!(f.activate(Field::RetryUnsafe), Activation::Done);
        assert_eq!(f.commit(Field::MatchAdd, "/err(or)?/"), Ok(()));
        assert_eq!(f.commit(Field::MatchAdd, "denied"), Ok(()));
        assert!(f.commit(Field::ExtractAdd, "nope").is_err());
        assert_eq!(f.commit(Field::ExtractAdd, "token=|&"), Ok(()));
        assert_eq!(f.commit(Field::ExtractAdd, "/id=(\\d+)/"), Ok(()));
        assert_eq!(s.options.concurrency, 2);
        assert_eq!(s.options.throttle, Throttle::new(250, 40));
        assert_eq!(s.options.timeout, None);
        assert!(s.options.retry_non_idempotent);
        assert_eq!(s.grep_match[0].kind, MatchKind::Regex);
        assert_eq!(s.grep_match[1].kind, MatchKind::Literal);
        assert!(matches!(
            s.grep_extract[1].rule,
            ExtractRule::Regex { group: 1, .. }
        ));
        let rows = option_rows(&s);
        assert!(rows
            .iter()
            .any(|r| r.look == Look::Danger && r.value.contains("twice")));
        assert!(rows.iter().all(|r| r.field != Field::MatchAdd));
        let rows = check_rows(&s);
        for f in [Field::MatchAdd, Field::ExtractAdd] {
            assert!(rows.iter().any(|r| r.field == f), "{f:?}");
        }
    }

    #[test]
    fn redirects_say_what_is_followed_and_lead_to_the_scope() {
        let mut s = AttackSetup::default();
        let has =
            |s: &AttackSetup, text: &str| option_rows(s).iter().any(|r| r.value.contains(text));
        let way = |s: &AttackSetup| option_rows(s).iter().any(|r| r.field == Field::ScopeRules);
        assert!(has(&s, "‹ never ›") && !has(&s, "Follows") && !way(&s));
        s.options.redirects = RedirectPolicy::SameOrigin;
        assert!(has(&s, "‹ same origin ›") && has(&s, "scheme, host and port") && !way(&s));
        s.options.redirects = RedirectPolicy::Always;
        assert!(has(&s, "‹ in scope ›") && has(&s, "project scope allows · every hop") && way(&s));
    }

    #[test]
    fn selection_skips_notes() {
        let s = AttackSetup::default();
        let rows = check_rows(&s);
        let mut st = FormState::default();
        st.clamp(&rows, 5);
        assert!(rows[st.selected].selectable());
        st.step(&rows, 1, 5);
        assert!(rows[st.selected].selectable());
        st.step(&rows, 1000, 5);
        assert_eq!(st.field(&rows), Field::ExtractAdd);
    }
}
