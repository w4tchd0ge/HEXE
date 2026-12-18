//! Text edits for the quick toggles (E9 §6: the text is the one state; a
//! toggle writes or removes its term). Edits work on the top-level terms
//! of a filter that parses and keep every other item as it was typed.

use super::{parse, Expr, Field, Term};

/// The top-level items of `input`, or `None` if it does not parse.
fn items(input: &str) -> Option<Vec<Expr>> {
    let parsed = parse(input).ok()?;
    Some(match parsed.expr {
        Some(Expr::And(items)) => items,
        Some(e) => vec![e],
        None => Vec::new(),
    })
}

/// The term an item is, negated or not.
fn term_of(e: &Expr) -> Option<(&Term, bool)> {
    match e {
        Expr::Term(t) => Some((t, false)),
        Expr::Not { inner, .. } => match inner.as_ref() {
            Expr::Term(t) => Some((t, true)),
            _ => None,
        },
        _ => None,
    }
}

/// Joins kept items (their typed text, or a replacement) with one space.
fn rebuild(parts: Vec<String>) -> String {
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn typed(input: &str, e: &Expr) -> String {
    let s = e.span();
    input.get(s.start..s.end).unwrap_or_default().to_owned()
}

/// `input` without its top-level terms of `field` (negated ones too).
/// `None` if it does not parse.
pub fn remove_field(input: &str, field: Field) -> Option<String> {
    let parts = items(input)?
        .iter()
        .filter(|e| term_of(e).is_none_or(|(t, _)| t.field != field))
        .map(|e| typed(input, e))
        .collect();
    Some(rebuild(parts))
}

/// `input` with the values `drop` picks taken out of its plain (not
/// negated, no comparison) top-level terms of `field`; a term left with
/// none goes. `None` if it does not parse.
pub fn remove_values(input: &str, field: Field, drop: impl Fn(&str) -> bool) -> Option<String> {
    let parts = items(input)?
        .iter()
        .map(|e| match term_of(e) {
            Some((t, false)) if t.field == field && t.cmp.is_none() => {
                if !t.values.iter().any(|v| drop(&v.text)) {
                    return typed(input, e);
                }
                let mut kept = t.clone();
                kept.values.retain(|v| !drop(&v.text));
                if kept.values.is_empty() {
                    String::new()
                } else {
                    kept.to_string()
                }
            }
            _ => typed(input, e),
        })
        .collect();
    Some(rebuild(parts))
}

/// The values of the plain top-level terms of `field`, in order. `None`
/// if `input` does not parse.
pub fn term_values(input: &str, field: Field) -> Option<Vec<String>> {
    Some(
        items(input)?
            .iter()
            .filter_map(term_of)
            .filter(|(t, neg)| !neg && t.field == field && t.cmp.is_none())
            .flat_map(|(t, _)| t.values.iter().map(|v| v.text.clone()))
            .collect(),
    )
}

/// `input` with `term` added at the end (one space between).
pub fn append_term(input: &str, term: &str) -> String {
    let base = input.trim_end();
    if base.trim().is_empty() {
        term.to_owned()
    } else {
        format!("{base} {term}")
    }
}

/// `input` with `value` added to its first plain top-level term of
/// `field` (`status:4xx` → `status:4xx,5xx`: two terms would be an AND),
/// or a new term at the end. `None` if `input` does not parse.
pub fn add_value(input: &str, field: Field, value: &str) -> Option<String> {
    let items = items(input)?;
    let at = items.iter().position(
        |e| matches!(term_of(e), Some((t, false)) if t.field == field && t.cmp.is_none()),
    );
    let Some(at) = at else {
        let term = format!("{}:{}", field.name(), super::value_word(value));
        return Some(append_term(input, &term));
    };
    let parts = items
        .iter()
        .enumerate()
        .map(|(i, e)| match term_of(e) {
            Some((t, _)) if i == at => {
                let mut t = t.clone();
                t.values.push(super::Value {
                    text: value.to_owned(),
                    span: super::Span::default(),
                });
                t.to_string()
            }
            _ => typed(input, e),
        })
        .collect();
    Some(rebuild(parts))
}
