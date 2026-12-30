//! YAML text as a [`Value`], for hostile files.
//!
//! `saphyr-parser` only turns text into events; everything a document can
//! blow up with is bounded here. Each value costs one unit of a node budget
//! and its text counts against a byte budget. What an alias repeats is
//! charged again **before** it is copied, so an alias bomb runs out of
//! budget instead of memory. Depth is bounded by [`MAX_DEPTH`], and an alias
//! inside the very value it names is an error, not a loop.
//!
//! Scalars follow the YAML 1.2 core schema, with one deliberate exception:
//! a number written with a leading zero (`0123`) stays text, because in an
//! API description it is an example such as a phone number or a code.

use std::collections::HashMap;

use saphyr_parser::{Event, Parser, ScalarStyle, Tag};
use serde_json::{Map, Number, Value};

use super::{ApiSpecError, MAX_DEPTH, MAX_NODES};

/// Most bytes of text the values may hold, repeats included.
const MAX_TEXT: usize = 64 * 1024 * 1024;

/// A value being built.
enum Open {
    /// A list, and its anchor.
    List(Vec<Value>, usize),
    /// A mapping, the key waiting for its value, what `<<` merges, and its
    /// anchor.
    Map(Map<String, Value>, Option<String>, Vec<Value>, usize),
}

/// What a value costs: its nodes and its bytes of text.
#[derive(Clone, Copy, Default)]
struct Cost {
    nodes: usize,
    text: usize,
}

/// What is left to spend.
struct Budget {
    nodes: usize,
    text: usize,
}

impl Budget {
    fn spend(&mut self, c: Cost) -> Result<(), ApiSpecError> {
        match (
            self.nodes.checked_sub(c.nodes),
            self.text.checked_sub(c.text),
        ) {
            (Some(n), Some(t)) => {
                (self.nodes, self.text) = (n, t);
                Ok(())
            }
            _ => Err(ApiSpecError::TooManyValues),
        }
    }
}

fn cost(v: &Value) -> Cost {
    let mut out = Cost::default();
    let mut todo = vec![v];
    while let Some(v) = todo.pop() {
        out.nodes += 1;
        match v {
            Value::String(s) => out.text += s.len(),
            Value::Array(a) => todo.extend(a),
            Value::Object(o) => {
                out.text += o.keys().map(String::len).sum::<usize>();
                todo.extend(o.values());
            }
            _ => {}
        }
    }
    out
}

/// The first document of `text` as a value.
pub(super) fn parse(text: &str) -> Result<Value, ApiSpecError> {
    let mut parser = Parser::new_from_str(text);
    let mut budget = Budget {
        nodes: MAX_NODES,
        text: MAX_TEXT,
    };
    let mut anchors: HashMap<usize, (Value, Cost)> = HashMap::new();
    let mut stack: Vec<Open> = Vec::new();
    while let Some(event) = parser.next_event() {
        let (event, span) = event.map_err(|e| {
            ApiSpecError::Syntax(format!("line {}: {}", e.marker().line(), e.info()))
        })?;
        let line = span.start.line();
        let (value, anchor, plain) = match event {
            Event::Scalar(text, style, anchor, tag) => {
                budget.spend(Cost {
                    nodes: 1,
                    text: text.len(),
                })?;
                let plain = style == ScalarStyle::Plain;
                // A key is text whatever it looks like (`200:`, `on:`).
                let key = matches!(stack.last(), Some(Open::Map(_, None, ..)));
                let value = if key || !plain {
                    Value::String(text.into_owned())
                } else {
                    scalar(text.into_owned(), tag.as_deref())
                };
                (value, anchor, plain)
            }
            Event::Alias(id) => {
                let Some((v, c)) = anchors.get(&id) else {
                    return Err(ApiSpecError::Syntax(format!(
                        "line {line}: an alias refers to itself"
                    )));
                };
                budget.spend(*c)?;
                (v.clone(), 0, false)
            }
            Event::SequenceStart(anchor, _) => {
                open(&mut stack, Open::List(Vec::new(), anchor), &mut budget)?;
                continue;
            }
            Event::MappingStart(anchor, _) => {
                let map = Open::Map(Map::new(), None, Vec::new(), anchor);
                open(&mut stack, map, &mut budget)?;
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => match stack.pop() {
                Some(Open::List(v, anchor)) => (Value::Array(v), anchor, false),
                Some(Open::Map(mut m, _, merges, anchor)) => {
                    for (k, v) in merges.into_iter().flat_map(merged) {
                        // The mapping's own keys win over merged ones.
                        m.entry(k).or_insert(v);
                    }
                    (Value::Object(m), anchor, false)
                }
                None => return Err(ApiSpecError::Syntax(format!("line {line}: unbalanced"))),
            },
            Event::DocumentEnd | Event::StreamEnd => break,
            Event::Nothing | Event::StreamStart | Event::DocumentStart(_) => continue,
        };
        if anchor != 0 {
            let c = cost(&value);
            budget.spend(c)?;
            anchors.insert(anchor, (value.clone(), c));
        }
        match stack.last_mut() {
            None => return Ok(value),
            Some(Open::List(list, _)) => list.push(value),
            Some(Open::Map(map, key, merges, _)) => match key.take() {
                None => match value {
                    Value::String(k) if plain && k == "<<" => *key = Some("<<".to_owned()),
                    Value::String(k) => *key = Some(k),
                    other => match key_text(&other) {
                        Some(k) => *key = Some(k),
                        None => {
                            return Err(ApiSpecError::Syntax(format!(
                                "line {line}: a key that is not plain text"
                            )))
                        }
                    },
                },
                Some(k) if k == "<<" && matches!(value, Value::Object(_) | Value::Array(_)) => {
                    merges.push(value);
                }
                Some(k) => {
                    map.insert(k, value);
                }
            },
        }
    }
    Err(ApiSpecError::Empty)
}

/// Opens a list or mapping, unless it nests too deep.
fn open(stack: &mut Vec<Open>, what: Open, budget: &mut Budget) -> Result<(), ApiSpecError> {
    if stack.len() >= MAX_DEPTH {
        return Err(ApiSpecError::TooDeep);
    }
    budget.spend(Cost { nodes: 1, text: 0 })?;
    stack.push(what);
    Ok(())
}

/// The pairs `<<: value` brings in: a mapping's, or each of a list's.
fn merged(v: Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        Value::Array(a) => a
            .into_iter()
            .filter_map(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .flatten()
            .collect(),
        _ => Vec::new(),
    }
}

/// An aliased scalar as a key.
fn key_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => Some("null".to_owned()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A plain scalar by the core schema.
fn scalar(s: String, tag: Option<&Tag>) -> Value {
    if tag.is_some_and(|t| t.is_yaml_core_schema() && t.suffix == "str") {
        return Value::String(s);
    }
    match s.as_str() {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    match number(&s) {
        Some(n) => Value::Number(n),
        None => Value::String(s),
    }
}

fn number(s: &str) -> Option<Number> {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let first = *digits.as_bytes().first()?;
    if !(first.is_ascii_digit() || first == b'.') {
        return None;
    }
    let radix = |r: &str, base| i64::from_str_radix(r, base).ok().map(Number::from);
    if let Some(hex) = s.strip_prefix("0x") {
        return radix(hex, 16);
    }
    if let Some(oct) = s.strip_prefix("0o") {
        return radix(oct, 8);
    }
    let second = digits.as_bytes().get(1);
    if first == b'0' && second.is_some_and(u8::is_ascii_digit) {
        return None;
    }
    if let Ok(n) = s.parse::<i64>() {
        return Some(n.into());
    }
    if let Ok(n) = s.parse::<u64>() {
        return Some(n.into());
    }
    if !digits
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    s.parse::<f64>().ok().and_then(Number::from_f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scalars_follow_the_core_schema() {
        let v = parse(
            "a: 1\nb: 1.5\nc: true\nd: ~\ne: '1'\nf: 0123\ng: 2024-01-02\nh: 0x1f\ni: !!str 5\n\
             200: ok\nj: -7\nk: .5\nl: 1.2.3\nm:\n",
        )
        .unwrap();
        assert_eq!(
            v,
            json!({"a":1,"b":1.5,"c":true,"d":null,"e":"1","f":"0123","g":"2024-01-02",
                   "h":31,"i":"5","200":"ok","j":-7,"k":0.5,"l":"1.2.3","m":null})
        );
    }

    #[test]
    fn aliases_and_merge_keys() {
        let v = parse("x: &b {p: 1, q: 2}\ny:\n  <<: *b\n  q: 3\nz: [*b, *b]\n").unwrap();
        assert_eq!(v["y"], json!({"q":3,"p":1}));
        assert_eq!(v["z"][1], json!({"p":1,"q":2}));
        assert!(parse("a: &a [*a]").is_err());
        assert!(parse("? [a, b]\n: c\n").is_err());
        assert_eq!(parse(""), Err(ApiSpecError::Empty));
        assert_eq!(parse("a: 1\n---\nb: 2\n").unwrap(), json!({"a":1}));
    }

    #[test]
    fn an_alias_bomb_runs_out_of_budget() {
        let mut s = String::from("a0: &a0 [lol,lol,lol,lol,lol,lol,lol,lol,lol]\n");
        for i in 1..20 {
            let r = format!("*a{}", i - 1);
            s.push_str(&format!("a{i}: &a{i} [{}]\n", [r.as_str(); 9].join(",")));
        }
        assert_eq!(parse(&s), Err(ApiSpecError::TooManyValues));
        // Few nodes, much text.
        let mut s = format!("t: &t {}\nl:\n", "x".repeat(1024 * 1024));
        for _ in 0..100 {
            s.push_str("  - *t\n");
        }
        assert_eq!(parse(&s), Err(ApiSpecError::TooManyValues));
        assert!(parse(&"[".repeat(100_000)).is_err());
        assert_eq!(parse(&"- ".repeat(100_000)), Err(ApiSpecError::TooDeep));
    }
}
