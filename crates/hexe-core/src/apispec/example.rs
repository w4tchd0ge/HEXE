//! Example values for an operation: from the file's own examples, else its
//! defaults, else the schema's type.
//!
//! All of it is bounded, because a few bytes of the file can be used again
//! by every property, parameter, method and path that refers to them:
//!
//! - One example has at most [`MAX_VALUES`] values, [`MAX_LEVELS`] deep, and
//!   the bytes of its [`Room`]; a `$ref` that is already being followed ends
//!   there.
//! - **Work.** The whole file shares [`MAX_STEPS`]. Everything that is looked
//!   at once per use is charged, by its size, also what is then not taken.
//! - **What is kept.** Every value of a request (path, query, header, cookie,
//!   form, body) is charged to the file's [`MAX_KEPT`], and those outside the
//!   body to the operation's [`MAX_PARAM_TEXT`] too.
//!
//! What does not fit is left out and counted ([`Notes`]); what fits stays.
//!
//! Credentials are never invented and never taken from the project: a
//! security scheme gives a header with a placeholder such as
//! `Bearer TOKEN_HERE`.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::request::{encode, header_name, parameters, Sketch};
use super::{Notes, MAX_PARAMS};

/// Work and text a file cost ([`MAX_STEPS`], [`MAX_KEPT`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Spent {
    /// Steps.
    pub steps: usize,
    /// Bytes kept.
    pub kept: usize,
}

/// Most values in one example.
const MAX_VALUES: usize = 500;
/// Deepest nesting of one example.
const MAX_LEVELS: usize = 8;
/// Largest example body.
const MAX_BODY: usize = 16 * 1024;
/// Largest value of one parameter.
pub(super) const MAX_PARAM: usize = 4 * 1024;
/// Most bytes of one operation's values outside its body.
pub(super) const MAX_PARAM_TEXT: usize = 48 * 1024;
/// Most bytes kept for one file: paths, summaries, values and bodies.
pub(super) const MAX_KEPT: usize = 16 * 1024 * 1024;
/// What keeping one name and value costs beside its bytes.
const ENTRY: usize = 64;
/// Work for one file: a schema visited, a value looked at or a `$ref`
/// followed is one step, and long text costs one more per [`STEP_BYTES`].
pub(super) const MAX_STEPS: usize = 3_000_000;
/// Most of [`MAX_STEPS`] that the parameters of one operation take, and its
/// body: one that is costly leaves the others theirs.
const MAX_PART_STEPS: usize = 16_000;
/// Work for the `$ref`s of path items, apart: examples that use up the rest
/// must not hide an operation.
const MAX_ITEM_STEPS: usize = 500_000;
/// Bytes of text that cost a step.
const STEP_BYTES: usize = 64;
/// Longest `$ref` followed.
const MAX_REF: usize = 1_024;
/// Most `$ref`s in a row.
const MAX_HOPS: usize = 32;
/// Most entries of a map or list looked at where one is enough.
const MAX_LOOK: usize = 50;
/// Where a parameter can be.
const PLACES: [&str; 6] = ["path", "query", "header", "cookie", "formData", "body"];
/// The boundary of a multipart example.
const BOUNDARY: &str = "hexe-example-boundary";

/// A scalar as text.
pub(super) fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Any value as a parameter's text.
fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        v => scalar_text(v).unwrap_or_else(|| v.to_string()),
    }
}

/// What one example may still take.
#[derive(Clone, Copy)]
struct Room {
    values: usize,
    bytes: usize,
}

impl Room {
    fn new(bytes: usize) -> Self {
        Self {
            values: MAX_VALUES,
            bytes,
        }
    }
}

/// `v` against `room`: whether it fits, what it takes, and how many values
/// were looked at to know. It stops where `v` stops fitting, so the look is
/// never much longer than `room`.
fn measure(v: &Value, room: Room) -> (Option<Room>, usize) {
    // Values found so far, with those still in `todo`; a list too long for
    // `room` is known by its length and not gone through.
    let (mut values, mut bytes, mut looked) = (1usize, 0usize, 1usize);
    let mut todo = vec![v];
    while values <= room.values && bytes <= room.bytes {
        let Some(v) = todo.pop() else {
            return (Some(Room { values, bytes }), looked);
        };
        match v {
            Value::String(s) => bytes = bytes.saturating_add(s.len()),
            Value::Array(a) => {
                values = values.saturating_add(a.len());
                if values <= room.values {
                    looked += a.len();
                    todo.extend(a);
                }
            }
            Value::Object(o) => {
                values = values.saturating_add(o.len());
                if values <= room.values {
                    bytes = o.keys().fold(bytes, |b, k| b.saturating_add(k.len()));
                    looked += o.len();
                    todo.extend(o.values());
                }
            }
            _ => {}
        }
    }
    (None, looked)
}

/// How well hexe can write a body of this type; lower is better.
fn rank(media: &str) -> u8 {
    let m = media.to_ascii_lowercase();
    if m.contains("json") || m.starts_with("*/") {
        0
    } else if m.starts_with("application/x-www-form-urlencoded") {
        1
    } else if m.starts_with("multipart/") {
        2
    } else if m.contains("xml") {
        3
    } else if m.starts_with("text/") {
        4
    } else {
        5
    }
}

/// Reads example values out of one description.
pub(super) struct Samples<'a> {
    root: &'a Value,
    v2: bool,
    steps: usize,
    item_steps: usize,
    /// Bytes the file may still keep.
    kept: usize,
    /// Bytes the operation may still keep outside its body.
    room: usize,
    bodies_left_out: usize,
    params_left_out: usize,
    items_left_out: usize,
    /// An example was cut short.
    cut: bool,
    remote: HashSet<&'a str>,
    broken: HashSet<&'a str>,
    /// The `$ref`s being followed right now.
    open: Vec<&'a str>,
}

impl<'a> Samples<'a> {
    pub(super) fn new(root: &'a Value, v2: bool) -> Self {
        Self {
            root,
            v2,
            steps: MAX_STEPS,
            item_steps: MAX_ITEM_STEPS,
            kept: MAX_KEPT,
            room: 0,
            bodies_left_out: 0,
            params_left_out: 0,
            items_left_out: 0,
            cut: false,
            remote: HashSet::new(),
            broken: HashSet::new(),
            open: Vec::new(),
        }
    }

    /// Adds what was skipped to `notes`.
    pub(super) fn note(&self, notes: &mut Notes) {
        notes.remote_refs = self.remote.len();
        notes.broken_refs = self.broken.len();
        notes.bodies_left_out = self.bodies_left_out;
        notes.params_left_out = self.params_left_out;
        notes.items_left_out = self.items_left_out;
        notes.incomplete = self.cut || self.steps == 0;
    }

    /// What was spent so far.
    pub(super) fn spent(&self) -> Spent {
        Spent {
            steps: MAX_STEPS - self.steps,
            kept: MAX_KEPT - self.kept,
        }
    }

    /// Pays for `n` steps of work; false once the budget is gone.
    fn charge(&mut self, n: usize) -> bool {
        self.steps = self.steps.saturating_sub(n);
        self.steps > 0
    }

    /// Runs `f` with [`MAX_PART_STEPS`] of the budget at most.
    fn part<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let all = self.steps;
        let share = all.min(MAX_PART_STEPS);
        self.steps = share;
        let out = f(self);
        self.cut |= self.steps == 0;
        self.steps += all - share;
        out
    }

    /// Charges `bytes` that are kept whatever is left (they are bounded per
    /// operation): less stays for values.
    pub(super) fn keep_always(&mut self, bytes: usize) {
        self.kept = self.kept.saturating_sub(bytes.saturating_add(ENTRY));
    }

    /// Whether `bytes` more can be kept outside a body, and charges them.
    fn keep(&mut self, bytes: usize) -> bool {
        let cost = bytes.saturating_add(ENTRY);
        match (self.room.checked_sub(cost), self.kept.checked_sub(cost)) {
            (Some(room), Some(kept)) => {
                (self.room, self.kept) = (room, kept);
                true
            }
            _ => false,
        }
    }

    /// Whether an example has to end here for want of room or budget.
    fn full(&mut self, room: &Room) -> bool {
        let full = room.values == 0 || self.steps == 0;
        self.cut |= full;
        full
    }

    /// A copy of `v` if it fits in `room`, which it then takes from.
    fn take(&mut self, v: &Value, room: &mut Room) -> Option<Value> {
        let (needs, looked) = measure(v, *room);
        let bytes = needs.map_or(0, |n| n.bytes);
        let paid = self.charge(looked.saturating_add(bytes / STEP_BYTES));
        let Some(needs) = needs.filter(|_| paid) else {
            self.cut = true;
            return None;
        };
        room.values -= needs.values;
        room.bytes -= needs.bytes;
        Some(v.clone())
    }

    /// What a `$ref` inside this file points at.
    fn lookup(&mut self, r: &'a str) -> Option<&'a Value> {
        if !self.charge(1 + r.len() / STEP_BYTES) {
            return None;
        }
        let Some(pointer) = r.strip_prefix('#') else {
            self.remote.insert(r);
            return None;
        };
        let found = if r.len() > MAX_REF {
            None
        } else if pointer.contains('%') {
            self.root.pointer(&decode(pointer))
        } else {
            self.root.pointer(pointer)
        };
        if found.is_none() {
            self.broken.insert(r);
        }
        found
    }

    /// `v`, or what its `$ref` leads to (`null` when that is nowhere).
    pub(super) fn resolve(&mut self, mut v: &'a Value) -> &'a Value {
        for _ in 0..MAX_HOPS {
            let Some(r) = v.get("$ref").and_then(Value::as_str) else {
                return v;
            };
            match self.lookup(r) {
                Some(next) => v = next,
                None => return &Value::Null,
            }
        }
        &Value::Null
    }

    /// The path item `v`, or what its `$ref` leads to. `None` when the
    /// budget for that ran out: its operations are not known then.
    pub(super) fn path_item(&mut self, v: &'a Value) -> Option<&'a Value> {
        if v.get("$ref").is_none() {
            return Some(v);
        }
        std::mem::swap(&mut self.steps, &mut self.item_steps);
        let item = self.resolve(v);
        let paid = self.steps > 0;
        std::mem::swap(&mut self.steps, &mut self.item_steps);
        if !paid {
            self.items_left_out += 1;
        }
        paid.then_some(item)
    }

    /// The first example a parameter, media type or schema names that fits.
    fn given(&mut self, v: &'a Value, room: &mut Room) -> Option<Value> {
        for k in ["example", "x-example"] {
            if let Some(e) = v.get(k).and_then(|e| self.take(e, room)) {
                return Some(e);
            }
        }
        match v.get("examples") {
            Some(Value::Array(a)) => a.iter().take(MAX_LOOK).find_map(|e| self.take(e, room)),
            Some(Value::Object(o)) => o.values().take(MAX_LOOK).find_map(|e| {
                self.charge(1);
                let e = self.resolve(e).get("value")?;
                self.take(e, room)
            }),
            _ => None,
        }
    }

    /// An example for `schema`, or `None` when there is nothing to show (a
    /// cycle, a schema out of reach, the limits).
    fn sample(&mut self, schema: &'a Value, level: usize, room: &mut Room) -> Option<Value> {
        let opened = self.open.len();
        let out = self.sample_ref(schema, level, room);
        self.open.truncate(opened);
        out
    }

    fn sample_ref(
        &mut self,
        mut schema: &'a Value,
        level: usize,
        room: &mut Room,
    ) -> Option<Value> {
        self.charge(1);
        if self.full(room) {
            return None;
        }
        if level > MAX_LEVELS {
            self.cut = true;
            return None;
        }
        room.values -= 1;
        for _ in 0..MAX_HOPS {
            let Some(r) = schema.get("$ref").and_then(Value::as_str) else {
                return self.sample_plain(schema, level, room);
            };
            if self.open.contains(&r) {
                return None;
            }
            self.open.push(r);
            schema = self.lookup(r)?;
        }
        None
    }

    /// The value a schema states: an example, a constant, a default or the
    /// first of its choices.
    fn stated(&mut self, schema: &'a Value, room: &mut Room) -> Option<Value> {
        if let Some(v) = self.given(schema, room) {
            return Some(v);
        }
        for k in ["const", "default"] {
            let v = schema.get(k).filter(|v| !v.is_null());
            if let Some(v) = v.and_then(|v| self.take(v, room)) {
                return Some(v);
            }
        }
        let choices = schema.get("enum").and_then(Value::as_array);
        for v in choices.into_iter().flatten().take(MAX_LOOK) {
            if v.is_null() {
                continue;
            }
            if let Some(v) = self.take(v, room) {
                return Some(v);
            }
        }
        None
    }

    fn sample_plain(&mut self, schema: &'a Value, level: usize, room: &mut Room) -> Option<Value> {
        if *schema == Value::Bool(false) {
            return None;
        }
        // What the schema states is this value, which is paid for already.
        room.values += 1;
        if let Some(v) = self.stated(schema, room) {
            return Some(v);
        }
        room.values -= 1;
        let list = |k: &str| schema.get(k).and_then(Value::as_array);
        let mut fields: Option<Map<String, Value>> = None;
        let mut other = None;
        for part in list("allOf").into_iter().flatten() {
            if self.full(room) {
                break;
            }
            match self.sample(part, level + 1, room) {
                Some(Value::Object(o)) => {
                    // Copied once more on each level it goes up.
                    self.charge(o.len());
                    fields.get_or_insert_with(Map::new).extend(o);
                }
                Some(v) => other = other.or(Some(v)),
                None => {}
            }
        }
        for k in ["oneOf", "anyOf"] {
            for part in list(k).into_iter().flatten().take(MAX_LOOK) {
                self.charge(1);
                // `null` is one of the choices of a nullable value.
                if part.get("type").and_then(Value::as_str) == Some("null") {
                    continue;
                }
                match self.sample(part, level + 1, room) {
                    Some(Value::Object(o)) => {
                        self.charge(o.len());
                        fields.get_or_insert_with(Map::new).extend(o);
                    }
                    Some(v) => other = other.or(Some(v)),
                    None => continue,
                }
                break;
            }
        }
        let ty = match schema.get("type") {
            Some(Value::String(s)) => Some(s.as_str()),
            Some(Value::Array(a)) => a
                .iter()
                .take(MAX_LOOK)
                .filter_map(Value::as_str)
                .find(|t| *t != "null"),
            _ => None,
        };
        let props = schema.get("properties").and_then(Value::as_object);
        if props.is_some() || ty == Some("object") || fields.is_some() {
            let mut out = fields.unwrap_or_default();
            for (name, prop) in props.into_iter().flatten() {
                self.charge(1);
                if self.full(room) {
                    break;
                }
                // The server sets these; a request does not send them.
                if prop.get("readOnly") == Some(&Value::Bool(true)) || name.len() > MAX_REF {
                    continue;
                }
                let Some(bytes) = room.bytes.checked_sub(name.len()) else {
                    self.cut = true;
                    continue;
                };
                room.bytes = bytes;
                if let Some(v) = self.sample(prop, level + 1, room) {
                    self.charge(name.len() / STEP_BYTES);
                    out.insert(name.clone(), v);
                }
            }
            if out.is_empty() {
                let extra = schema.get("additionalProperties").filter(|v| v.is_object());
                if let Some(v) = extra.and_then(|e| self.sample(e, level + 1, room)) {
                    out.insert("key".to_owned(), v);
                }
            }
            return Some(Value::Object(out));
        }
        if let Some(v) = other {
            return Some(v);
        }
        if let (Some(items), true) = (schema.get("items"), ty.is_none_or(|t| t == "array")) {
            return Some(Value::Array(
                self.sample(items, level + 1, room).into_iter().collect(),
            ));
        }
        Some(match ty {
            Some("integer" | "number") => schema
                .get("minimum")
                .filter(|m| m.is_number())
                .cloned()
                .unwrap_or_else(|| Value::from(1)),
            Some("boolean") => Value::Bool(true),
            Some("array") => Value::Array(Vec::new()),
            Some("null") => Value::Null,
            _ => {
                let s = string_for(schema);
                room.bytes = room.bytes.saturating_sub(s.len());
                Value::String(s)
            }
        })
    }

    /// The values the operation `op` of path item `item` opens with.
    pub(super) fn sketch(&mut self, path: &str, item: &'a Value, op: &'a Value) -> Sketch {
        let mut out = Sketch::default();
        let (body, form) = self.part(|s| s.outside(path, item, op, &mut out));
        self.part(|s| s.body(op, body, form, &mut out));
        out
    }

    /// Everything but the body. Returns the schema of a Swagger 2.0 body and
    /// the form fields.
    fn outside(
        &mut self,
        path: &str,
        item: &'a Value,
        op: &'a Value,
        out: &mut Sketch,
    ) -> (Option<&'a Value>, Vec<(String, Value, bool)>) {
        let mut cookies: Vec<String> = Vec::new();
        let mut form: Vec<(String, Value, bool)> = Vec::new();
        let mut body = None;
        let mut in_path: Vec<(&'a str, String)> = Vec::new();
        self.room = MAX_PARAM_TEXT;
        self.auth(op, out, &mut cookies);
        let accept = self.accept(op);
        out.headers.insert(0, ("Accept".to_owned(), accept));

        let mut headers: HashSet<String> = out
            .headers
            .iter()
            .map(|(n, _)| n.to_ascii_lowercase())
            .collect();
        // The body decides this one.
        headers.insert("content-type".to_owned());
        for p in self.params(item, op) {
            let place = p.get("in").and_then(Value::as_str).unwrap_or_default();
            if place == "body" {
                body = p.get("schema");
                continue;
            }
            let Some(name) = p.get("name").and_then(Value::as_str) else {
                continue;
            };
            // A header the request or a scheme's placeholder already has.
            if name.is_empty()
                || place == "header"
                    && (!header_name(name) || !headers.insert(name.to_ascii_lowercase()))
            {
                continue;
            }
            let value = self.param_value(p);
            let kept = match place {
                // Charged where the path uses it.
                "path" => {
                    in_path.push((name, joined(&value, ",")));
                    true
                }
                "query" => {
                    let mut pairs = Vec::new();
                    spread(p, name, &value, self.v2, &mut pairs);
                    let bytes = pairs.iter().map(|(k, v)| k.len() + v.len() + ENTRY).sum();
                    let kept = self.keep(bytes);
                    if kept {
                        out.query.append(&mut pairs);
                    }
                    kept
                }
                "header" => {
                    let value = joined(&value, ",");
                    let kept = self.keep(name.len() + value.len());
                    if kept {
                        out.headers.push((name.to_owned(), value));
                    }
                    kept
                }
                "cookie" => {
                    let pair = cookie(name, &joined(&value, ","));
                    let kept = self.keep(pair.len());
                    if kept {
                        cookies.push(pair);
                    }
                    kept
                }
                "formData" => {
                    let file = p.get("type").and_then(Value::as_str) == Some("file");
                    form.push((name.to_owned(), value, file));
                    true
                }
                _ => true,
            };
            if !kept {
                self.params_left_out += 1;
            }
        }
        // A request without a value here gets `1` when it is built.
        let spots = parameters(path);
        self.params_left_out += spots.len().saturating_sub(MAX_PARAMS);
        for r in spots.into_iter().take(MAX_PARAMS) {
            let name = path.get(r.start + 1..r.end - 1).unwrap_or_default();
            let name = decode(name);
            let value = in_path
                .iter()
                .find(|(n, v)| *n == name && !v.is_empty())
                .map_or("1", |(_, v)| v.as_str());
            if self.keep(value.len()) {
                out.path.push(value.to_owned());
            } else {
                self.params_left_out += 1;
                out.path.push("1".to_owned());
            }
        }
        if !cookies.is_empty() {
            out.headers.push(("Cookie".to_owned(), cookies.join("; ")));
        }
        (body, form)
    }

    fn body(
        &mut self,
        op: &'a Value,
        body: Option<&'a Value>,
        form: Vec<(String, Value, bool)>,
        out: &mut Sketch,
    ) {
        let made = if self.v2 {
            self.body_v2(op, body, form)
        } else {
            self.body_v3(op)
        };
        if let Some((media, text)) = made {
            self.charge(text.len() / STEP_BYTES);
            let cost = text.len() + media.len() + ENTRY;
            match self.kept.checked_sub(cost) {
                Some(kept) if text.len() <= MAX_BODY => {
                    self.kept = kept;
                    out.headers.push(("Content-Type".to_owned(), media));
                    out.body = Some(text);
                }
                _ => self.bodies_left_out += 1,
            }
        }
    }

    /// The operation's parameters, at most [`MAX_PARAMS`]; its own replace
    /// the path's of the same name and place.
    fn params(&mut self, item: &'a Value, op: &'a Value) -> Vec<&'a Value> {
        let mut out: Vec<&'a Value> = Vec::new();
        let mut seen: HashSet<(&'a str, &'a str)> = HashSet::new();
        for list in [op, item] {
            let list = list.get("parameters").and_then(Value::as_array);
            let list = list.map(Vec::as_slice).unwrap_or_default();
            for (i, p) in list.iter().enumerate() {
                let p = self.resolve(p);
                if out.len() >= MAX_PARAMS || !self.charge(1) {
                    self.params_left_out += list.len() - i;
                    break;
                }
                let word = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
                let (name, place) = (word("name"), word("in"));
                if !PLACES.contains(&place) {
                    continue;
                }
                if name.len() > MAX_REF {
                    self.params_left_out += 1;
                    continue;
                }
                self.charge(name.len() / STEP_BYTES);
                if seen.insert((name, place)) {
                    out.push(p);
                }
            }
        }
        out
    }

    fn param_value(&mut self, p: &'a Value) -> Value {
        let room = &mut Room::new(MAX_PARAM);
        if let Some(v) = self.given(p, room) {
            return v;
        }
        // Swagger 2.0 writes the type on the parameter itself.
        if let Some(s) = p.get("schema") {
            return self.sample(s, 0, room).unwrap_or(Value::Null);
        }
        if let Some(c) = p.get("content").and_then(Value::as_object) {
            let v = c.values().next().and_then(|m| self.media(m, room));
            return Value::String(v.map(|v| v.to_string()).unwrap_or_default());
        }
        self.sample(p, 0, room).unwrap_or(Value::Null)
    }

    /// The example of a media type object.
    fn media(&mut self, m: &'a Value, room: &mut Room) -> Option<Value> {
        match self.given(m, room) {
            Some(v) => Some(v),
            None => self.sample(m.get("schema")?, 0, room),
        }
    }

    /// What the operation's first good answer is made of.
    fn accept(&mut self, op: &'a Value) -> String {
        let mut types: Vec<&'a str> = Vec::new();
        if self.v2 {
            let list = op.get("produces").or_else(|| self.root.get("produces"));
            let list = list.and_then(Value::as_array);
            types.extend(
                list.into_iter()
                    .flatten()
                    .take(MAX_LOOK)
                    .filter_map(Value::as_str),
            );
        } else {
            let answers = op.get("responses").and_then(Value::as_object);
            for (code, r) in answers.into_iter().flatten().take(MAX_LOOK) {
                if types.len() >= MAX_LOOK {
                    break;
                }
                if code.starts_with('2') || code == "default" {
                    let content = self.resolve(r).get("content").and_then(Value::as_object);
                    types.extend(
                        content
                            .into_iter()
                            .flat_map(Map::keys)
                            .take(MAX_LOOK)
                            .map(String::as_str),
                    );
                }
            }
        }
        self.charge(types.len());
        types
            .into_iter()
            .filter(|t| media_ok(t))
            .min_by_key(|t| rank(t))
            .unwrap_or("*/*")
            .to_owned()
    }

    /// A placeholder for the first way in the operation names.
    fn auth(&mut self, op: &'a Value, out: &mut Sketch, cookies: &mut Vec<String>) {
        let needs = op.get("security").or_else(|| self.root.get("security"));
        let first = needs
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LOOK)
            .filter_map(Value::as_object)
            .find(|s| !s.is_empty());
        let schemes = if self.v2 {
            self.root.get("securityDefinitions")
        } else {
            self.root
                .get("components")
                .and_then(|c| c.get("securitySchemes"))
        };
        for name in first.into_iter().flat_map(Map::keys).take(8) {
            let name = Some(name).filter(|n| n.len() <= MAX_REF);
            let Some(s) = name.and_then(|n| schemes?.get(n)) else {
                continue;
            };
            let s = self.resolve(s);
            let word = |k: &str| {
                let w = s.get(k).and_then(Value::as_str);
                w.filter(|w| w.len() <= MAX_REF).unwrap_or_default()
            };
            let bearer = "Bearer TOKEN_HERE".to_owned();
            let basic = "Basic BASE64_USER_PASSWORD_HERE".to_owned();
            let authorization = match (word("type"), word("scheme").to_ascii_lowercase().as_str()) {
                ("basic", _) | ("http", "basic") => basic,
                ("http", "bearer") | ("oauth2" | "openIdConnect", _) => bearer,
                ("http", _) if header_name(word("scheme")) => {
                    format!("{} CREDENTIALS_HERE", word("scheme"))
                }
                ("apiKey", _) => {
                    let (key, value) = (word("name"), "API_KEY_HERE".to_owned());
                    if !self.keep(key.len() + value.len()) {
                        self.params_left_out += 1;
                        continue;
                    }
                    match word("in") {
                        "header" if header_name(key) => out.headers.push((key.to_owned(), value)),
                        "query" if !key.is_empty() => {
                            out.query.push((key.to_owned(), value));
                        }
                        "cookie" if !key.is_empty() => cookies.push(cookie(key, &value)),
                        _ => {}
                    }
                    continue;
                }
                _ => continue,
            };
            if self.keep(authorization.len()) {
                out.headers
                    .push(("Authorization".to_owned(), authorization));
            } else {
                self.params_left_out += 1;
            }
        }
    }

    /// The value a body is written from. Without budget there is none, and
    /// `null` would only look like one.
    fn body_value(&mut self, value: Option<Value>) -> Option<Value> {
        if value.is_none() && self.steps == 0 {
            self.bodies_left_out += 1;
            return None;
        }
        Some(value.unwrap_or(Value::Null))
    }

    fn body_v3(&mut self, op: &'a Value) -> Option<(String, String)> {
        let body = self.resolve(op.get("requestBody")?);
        let content = body.get("content")?.as_object()?;
        let (media, m) = content
            .iter()
            .take(MAX_LOOK)
            .filter(|(k, _)| media_ok(k))
            .min_by_key(|(k, _)| rank(k))?;
        let value = self.media(m, &mut Room::new(MAX_BODY));
        let value = self.body_value(value)?;
        self.write(media, value, m.get("schema"), &[])
    }

    fn body_v2(
        &mut self,
        op: &'a Value,
        schema: Option<&'a Value>,
        form: Vec<(String, Value, bool)>,
    ) -> Option<(String, String)> {
        let consumes = op.get("consumes").or_else(|| self.root.get("consumes"));
        let mut types: Vec<&'a str> = consumes
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LOOK)
            .filter_map(Value::as_str)
            .filter(|t| media_ok(t))
            .collect();
        types.sort_by_key(|t| rank(t));
        if !form.is_empty() {
            let files: Vec<String> = form
                .iter()
                .filter(|(_, _, file)| *file)
                .map(|(n, ..)| n.clone())
                .collect();
            let multipart =
                !files.is_empty() || types.first().is_some_and(|t| t.starts_with("multipart/"));
            let media = if multipart {
                "multipart/form-data"
            } else {
                "application/x-www-form-urlencoded"
            };
            let fields = form.into_iter().map(|(n, v, _)| (n, v)).collect();
            return self.write(media, Value::Object(fields), None, &files);
        }
        let schema = schema?;
        let value = self.sample(schema, 0, &mut Room::new(MAX_BODY));
        let value = self.body_value(value)?;
        let media = types.first().copied().unwrap_or("application/json");
        self.write(media, value, Some(schema), &[])
    }

    /// `value` written as `media`, and the `Content-Type` that says so.
    fn write(
        &mut self,
        media: &str,
        value: Value,
        schema: Option<&'a Value>,
        files: &[String],
    ) -> Option<(String, String)> {
        let media = if media.contains('*') {
            "application/json"
        } else {
            media
        };
        let plain = matches!(value, Value::String(_));
        Some(match rank(media) {
            0 => {
                // An example is often written as JSON inside a string.
                let body = match &value {
                    Value::String(s) if serde_json::from_str::<Value>(s).is_ok() => s.clone(),
                    v => serde_json::to_string_pretty(v).ok()?,
                };
                (media.to_owned(), body)
            }
            1 if !plain => {
                let mut pairs = Vec::new();
                for (k, v) in value.as_object().into_iter().flatten() {
                    pairs.push(format!("{}={}", encode(k), encode(&joined(v, ","))));
                }
                (media.to_owned(), pairs.join("&"))
            }
            2 if !plain => {
                let props = schema
                    .map(|s| self.resolve(s))
                    .and_then(|s| s.get("properties"));
                let mut body = String::new();
                for (k, v) in value.as_object().into_iter().flatten() {
                    let file = files.contains(k)
                        || props.and_then(|p| p.get(k)).is_some_and(|p| {
                            p.get("format").and_then(Value::as_str) == Some("binary")
                                || p.get("contentMediaType").is_some()
                        });
                    let name: String = k
                        .chars()
                        .map(|c| if c.is_control() || c == '"' { '_' } else { c })
                        .collect();
                    body.push_str(&format!(
                        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\""
                    ));
                    if file {
                        body.push_str("; filename=\"example.txt\"\r\nContent-Type: text/plain");
                    }
                    body.push_str("\r\n\r\n");
                    body.push_str(&joined(v, ","));
                    body.push_str("\r\n");
                }
                body.push_str(&format!("--{BOUNDARY}--\r\n"));
                let kind = media.split(';').next().unwrap_or(media);
                (format!("{kind}; boundary={BOUNDARY}"), body)
            }
            3 if !plain => {
                let root = schema.and_then(|s| {
                    let named = self.resolve(s).get("xml").and_then(|x| x.get("name"));
                    named
                        .and_then(Value::as_str)
                        .or_else(|| s.get("$ref")?.as_str()?.rsplit('/').next())
                });
                let mut body = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
                xml(root.unwrap_or("root"), &value, &mut body);
                (media.to_owned(), body)
            }
            _ => (media.to_owned(), text(&value)),
        })
    }
}

/// Whether a media type can stand in a header.
fn media_ok(t: &str) -> bool {
    !t.is_empty() && t.len() <= 200 && t.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// `value` as one element (attributes and namespaces are left out).
fn xml(name: &str, value: &Value, out: &mut String) {
    let ok = name.len() <= 256
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    let name = if ok { name } else { "item" };
    if let Value::Array(items) = value {
        for v in items {
            // A list in a list keeps its own element, so this ends.
            match v {
                Value::Array(_) => xml(name, &Value::String(v.to_string()), out),
                v => xml(name, v, out),
            }
        }
        return;
    }
    out.push_str(&format!("<{name}>"));
    match value {
        Value::Object(o) => {
            for (k, v) in o {
                xml(k, v, out);
            }
        }
        v => {
            for c in text(v).chars() {
                match c {
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '&' => out.push_str("&amp;"),
                    c => out.push(c),
                }
            }
        }
    }
    out.push_str(&format!("</{name}>"));
}

/// A list's items joined, anything else as its text.
fn joined(v: &Value, by: &str) -> String {
    match v {
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(by),
        v => text(v),
    }
}

/// A cookie pair that stays one pair.
fn cookie(name: &str, value: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_control() && !matches!(c, ';' | ',' | ' '))
            .collect()
    };
    format!("{}={}", clean(name), clean(value))
}

/// Adds a query parameter the way its style writes lists and objects.
fn spread(p: &Value, name: &str, v: &Value, v2: bool, out: &mut Vec<(String, String)>) {
    let word = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
    let explode = if v2 {
        word("collectionFormat") == "multi"
    } else {
        p.get("explode").and_then(Value::as_bool) != Some(false)
    };
    let by = match (word("style"), word("collectionFormat")) {
        ("spaceDelimited", _) | (_, "ssv") => " ",
        ("pipeDelimited", _) | (_, "pipes") => "|",
        (_, "tsv") => "\t",
        _ => ",",
    };
    let deep = word("style") == "deepObject";
    match v {
        Value::Array(a) if explode && !a.is_empty() => {
            for v in a.iter().take(MAX_LOOK) {
                out.push((name.to_owned(), text(v)));
            }
        }
        Value::Object(o) if !v2 && (deep || explode) && p.get("content").is_none() => {
            for (k, v) in o.iter().take(MAX_LOOK) {
                let key = if deep {
                    format!("{name}[{k}]")
                } else {
                    k.clone()
                };
                out.push((key, joined(v, ",")));
            }
        }
        v => out.push((name.to_owned(), joined(v, by))),
    }
}

/// A string that fits the schema's format.
fn string_for(schema: &Value) -> String {
    let format = schema
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let s = match format {
        "date" => "2024-01-31",
        "date-time" => "2024-01-31T12:00:00Z",
        "time" => "12:00:00Z",
        "duration" => "P1D",
        "email" | "idn-email" => "user@example.com",
        "hostname" | "idn-hostname" => "example.com",
        "ipv4" => "192.0.2.1",
        "ipv6" => "2001:db8::1",
        "uri" | "url" | "iri" => "https://example.com/",
        "uri-reference" | "iri-reference" => "/example",
        "uuid" | "guid" => "00000000-0000-4000-8000-000000000001",
        "byte" => "ZXhhbXBsZQ==",
        "password" => "password",
        _ => "string",
    };
    let least = schema.get("minLength").and_then(Value::as_u64).unwrap_or(0);
    let mut s = s.to_owned();
    if format.is_empty() {
        while (s.len() as u64) < least.min(64) {
            s.push('a');
        }
    }
    s
}

/// `s` with its `%XX` escapes read (invalid UTF-8 replaced).
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |n: usize| b.get(i + n).and_then(|c| char::from(*c).to_digit(16));
        match (c, hex(1), hex(2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or_default());
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Knowing that a value does not fit costs no more than one that does.
    #[test]
    fn a_look_at_a_value_ends_where_it_stops_fitting() {
        let room = Room::new(100);
        let fits = |v: &Value| measure(v, room).0.map(|r| (r.values, r.bytes));
        assert_eq!(fits(&json!({"ab": ["c", 1], "d": null})), Some((5, 4)));
        assert_eq!(fits(&json!("x".repeat(100))), Some((1, 100)));
        assert_eq!(fits(&json!("x".repeat(101))), None);
        assert_eq!(fits(&json!(vec![0; MAX_VALUES - 1])), Some((MAX_VALUES, 0)));
        let wide = json!(vec![vec![0; 400]; 400]);
        for v in [json!(vec![0; 100_000]), wide] {
            let (needs, looked) = measure(&v, room);
            assert!(needs.is_none() && looked <= MAX_VALUES + 1, "{looked}");
        }
    }
}
