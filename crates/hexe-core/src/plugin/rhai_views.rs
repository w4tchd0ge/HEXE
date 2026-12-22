//! Views declared by a Rhai script (TV5): the script's maps and arrays
//! become the same core types a native plugin builds
//! ([`ViewSpec`], [`ViewModel`], [`ViewResponse`]), and from there on the
//! same code validates and clamps them (`docs/PLUGIN_VIEWS.md` has the
//! author's side).
//!
//! ```text
//! fn views()                 -> [ #{ id, title, panes: [ #{ title, kind } ],
//!                                    split: #{ axis, shares }, lens, keys: [ #{ key, action } ] } ]
//! fn view(id)                -> #{ panes: [ pane ], actions: [ #{ id, label, enabled, reason } ], status }
//! fn on_view_event(id, ev)   -> #{ model: <as view(id)>, effects: [ effect ] }
//!
//! pane    #{ kind: "list",      title, rows:  [ line ] }
//!         #{ kind: "rows",      title, columns, empty: line,
//!            rows: [ #{ key, cells: [ line ] | line: line, entity: "host:a.example", actions: [ "id" ] } ] }
//!         #{ kind: "table",     title, columns: [ "Header" | #{ header, align } ], rows: [ [ line ] ] }
//!         #{ kind: "text",      title, lines: [ line ] }
//!         #{ kind: "key_value", title, pairs: [ [ label, line ] | #{ label, value } ] }
//! line    "text" | 42 | #{ text, role } | [ "text" | #{ text, role } ]
//! ev      #{ kind: "opened" | "closed" | "select" | "activate" | "invoke" | "input",
//!            pane, row, action, text }
//!         #{ kind: "row_select" | "row_activate" | "row_invoke", pane, key, action }  (about a `rows` pane)
//! effect  #{ effect: "notify", text } | #{ effect: "recast", request, host, port, tls }
//!         | #{ effect: "open_exchange", id } | #{ effect: "finding", title, severity, detail }
//! ```
//!
//! What is wrong with a shape is never a panic of hexe's and never
//! silent:
//!
//! - A **declaration** that cannot be read (no `id`, a bad id, `panes`
//!   missing or not an array, a pane that is no map) refuses that view,
//!   listed with its reason; the script's other views stand. `views()`
//!   itself failing or not returning an array fails the load.
//! - A **model** or an **answer** that cannot be read (not a map, `panes`
//!   missing or not an array, a pane without a `kind`, a row that is no
//!   line) is the script's fault: the call panics inside the containment
//!   the registry runs every provider call under, so the plugin is
//!   disabled and its tab shows the error pane with the reason. So does a
//!   script error and a budget overrun.
//! - A pane `kind` this build does not know becomes
//!   [`PaneModel::Unsupported`]: the placeholder, not an error. An effect
//!   it does not know is skipped.
//!
//! Sizes: Rhai's own limits bound what a script can build (array and map
//! length, string size, operations, time: [`Budget`](super::rhai_bridge::Budget));
//! the converter then takes at most one element past each of the view
//! model's caps, so [`ViewModel::clamp`] still sees that something was cut
//! and flags it.
//!
//! The `rows` pane (plugin API 1.9, ST6.3) is a kind of its own, not new
//! keys on a `list` row (a v1 row is a span map: a `key` in it would
//! change an old script's tree). Any script may use it, a bare `.rhai`
//! too (design D9 gates only defaults). A row that is not a map is the
//! script's fault like any other unreadable row; a key, an entity or a row
//! action that cannot stand is fixed and counted by the clamp
//! ([`RowsPane`]), never a fault. A process plugin's answers are read by
//! these same functions (PC8 §4.2), so its caps and refusals are these.
//!
//! The model's `rev` is the bridge's: a counter, so of two models the one
//! made later is the newer. A script does not supply one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use rhai::{Array, Dynamic, Map};

use crate::history::HistoryId;

use super::rhai_bridge::{as_int, get_int, get_string, parse_severity, Script};
use super::surface::{FindingSide, PluginFinding};
use super::view::{
    ActionDecl, Align, Column, KeyHint, LensName, PaneDecl, PaneKind, PaneModel, RecastRequest,
    SplitAxis, SplitDecl, StyleRole, StyledLine, StyledSpan, ViewEffect, ViewError, ViewEvent,
    ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec, MAX_ACTIONS, MAX_COLUMNS, MAX_EFFECTS,
    MAX_PANES, MAX_ROWS, MAX_SPANS, MAX_VIEWS_PER_PLUGIN,
};
use super::view::{ActionId, RowDecl, RowsPane, MAX_ENTITY_BYTES, MAX_ROW_KEY};

/// Most view declarations read from one `views()` answer: the cap per
/// plugin and room for the refusals that are worth showing.
const MAX_DECLARED: usize = MAX_VIEWS_PER_PLUGIN + 16;

/// A script's views.
pub(super) struct RhaiViews {
    script: Script,
    has_event: bool,
    /// What `views()` declared: read once, when the provider is made.
    specs: Vec<ViewSpec>,
    refused: Vec<(String, ViewError)>,
    /// Why `views()` could not be read at all (said when the views
    /// register, which fails the load).
    broken: Mutex<Option<String>>,
    /// The next model's `rev`.
    rev: AtomicU64,
}

impl RhaiViews {
    /// Calls the script's `views()` and reads what it declares.
    pub(super) fn new(script: Script, has_event: bool) -> Self {
        let (specs, refused, broken) = match script.call("views", (), true) {
            Ok(value) => match value.try_cast::<Array>() {
                Some(arr) => {
                    let (specs, refused) = parse_specs(arr);
                    (specs, refused, None)
                }
                None => (
                    Vec::new(),
                    Vec::new(),
                    Some("views() must return an array".to_owned()),
                ),
            },
            Err(e) => (Vec::new(), Vec::new(), Some(e)),
        };
        Self {
            script,
            has_event,
            specs,
            refused,
            broken: Mutex::new(broken),
            rev: AtomicU64::new(1),
        }
    }

    /// The ids of the views that could be declared.
    pub(super) fn view_ids(&self) -> Vec<ViewId> {
        self.specs.iter().map(|s| s.id.clone()).collect()
    }

    fn next_rev(&self) -> u64 {
        self.rev.fetch_add(1, Ordering::Relaxed)
    }
}

impl ViewProvider for RhaiViews {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let broken = self
            .broken
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(why) = broken {
            // Contained by the registry: the load fails with this text.
            panic!("rhai views: {why}");
        }
        self.specs.clone()
    }

    fn refused_specs(&self) -> Vec<(String, ViewError)> {
        self.refused.clone()
    }

    fn view_model(&self, view: &ViewId) -> ViewModel {
        // Read-only: `view(id)` cannot write to the store.
        let value = match self.script.call("view", (view.as_str().to_owned(),), false) {
            Ok(v) => v,
            Err(e) => panic!("rhai view: {e}"),
        };
        match parse_model(value, self.next_rev()) {
            Ok(model) => model,
            Err(e) => panic!("rhai view: {e}"),
        }
    }

    fn on_view_event(&self, view: &ViewId, event: ViewEvent) -> ViewResponse {
        if !self.has_event {
            return ViewResponse::default();
        }
        let Some(ev) = event_map(&event) else {
            return ViewResponse::default();
        };
        let value = match self
            .script
            .call("on_view_event", (view.as_str().to_owned(), ev), true)
        {
            Ok(v) => v,
            Err(e) => panic!("rhai on_view_event: {e}"),
        };
        match parse_response(value, || self.next_rev()) {
            Ok(response) => response,
            Err(e) => panic!("rhai on_view_event: {e}"),
        }
    }
}

/// What a script is told about an event; `None` for one a newer core
/// adds, which a script is not told.
fn event_map(event: &ViewEvent) -> Option<Map> {
    let mut map = Map::new();
    let kind = match event {
        ViewEvent::Opened => "opened",
        ViewEvent::Closed => "closed",
        ViewEvent::Select { pane, row } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("row".into(), as_int(*row).into());
            "select"
        }
        ViewEvent::Activate { pane, row } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("row".into(), as_int(*row).into());
            "activate"
        }
        ViewEvent::Invoke { action } => {
            map.insert("action".into(), action.as_str().to_owned().into());
            "invoke"
        }
        ViewEvent::Input { pane, text } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("text".into(), text.clone().into());
            "input"
        }
        ViewEvent::RowSelect { pane, key } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("key".into(), key.clone().into());
            "row_select"
        }
        ViewEvent::RowActivate { pane, key } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("key".into(), key.clone().into());
            "row_activate"
        }
        ViewEvent::RowInvoke { pane, key, action } => {
            map.insert("pane".into(), as_int(*pane).into());
            map.insert("key".into(), key.clone().into());
            map.insert("action".into(), action.as_str().to_owned().into());
            "row_invoke"
        }
        #[allow(unreachable_patterns)]
        _ => return None,
    };
    map.insert("kind".into(), kind.into());
    Some(map)
}

/// The array under `key`: `Ok(None)` when the key is absent or `()`,
/// an error when it holds something else.
fn array_of(map: &Map, key: &str) -> Result<Option<Array>, String> {
    match map.get(key) {
        None => Ok(None),
        Some(d) if d.is_unit() => Ok(None),
        Some(d) => d
            .clone()
            .try_cast::<Array>()
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be an array")),
    }
}

/// Reads the declarations `views()` returned: the views that can be
/// declared and, with the id each was given, the ones that cannot.
fn parse_specs(arr: Array) -> (Vec<ViewSpec>, Vec<(String, ViewError)>) {
    let mut specs = Vec::new();
    let mut refused = Vec::new();
    for (n, entry) in arr.into_iter().take(MAX_DECLARED).enumerate() {
        match parse_spec(entry) {
            Ok(spec) => specs.push(spec),
            Err((id, why)) => {
                let id = id.unwrap_or_else(|| format!("entry {}", n + 1));
                refused.push((id, why));
            }
        }
    }
    (specs, refused)
}

fn malformed(text: &str) -> ViewError {
    ViewError::Malformed(text.to_owned())
}

/// One declaration; the error carries the id when one could be read.
fn parse_spec(entry: Dynamic) -> Result<ViewSpec, (Option<String>, ViewError)> {
    let Some(map) = entry.try_cast::<Map>() else {
        return Err((None, malformed("a view is a map")));
    };
    let Some(raw_id) = get_string(&map, "id") else {
        return Err((None, malformed("no `id`")));
    };
    let refuse = |why: ViewError| (Some(raw_id.clone()), why);
    let id = ViewId::new(&raw_id).map_err(refuse)?;
    let panes = match array_of(&map, "panes") {
        Ok(Some(panes)) => panes,
        Ok(None) => return Err(refuse(malformed("no `panes`"))),
        Err(e) => return Err(refuse(ViewError::Malformed(e))),
    };
    let mut decls = Vec::new();
    // One past the cap, so the ordinary check refuses a fifth pane.
    for pane in panes.into_iter().take(MAX_PANES + 1) {
        let Some(pane) = pane.try_cast::<Map>() else {
            return Err(refuse(malformed("a pane is a map")));
        };
        let kind = match get_string(&pane, "kind").as_deref().map(pane_kind) {
            Some(Some(kind)) => kind,
            // A widget a newer hexe draws: the model's pane shows the
            // placeholder; the declaration needs some kind.
            Some(None) => PaneKind::Text,
            None => return Err(refuse(malformed("a pane has no `kind`"))),
        };
        decls.push(PaneDecl::new(
            get_string(&pane, "title").unwrap_or_default(),
            kind,
        ));
    }
    let title = get_string(&map, "title").unwrap_or_else(|| raw_id.clone());
    let mut spec = ViewSpec::new(id, title, decls);
    match map.get("split") {
        None => {}
        Some(d) if d.is_unit() => {}
        Some(d) => {
            let Some(split) = d.clone().try_cast::<Map>() else {
                return Err(refuse(malformed("`split` must be a map")));
            };
            let axis = match get_string(&split, "axis").as_deref() {
                Some("rows") => SplitAxis::Rows,
                Some("cols") | None => SplitAxis::Cols,
                Some(_) => return Err(refuse(malformed("`split.axis` is \"cols\" or \"rows\""))),
            };
            let shares = match array_of(&split, "shares") {
                Ok(shares) => shares.unwrap_or_default(),
                Err(e) => return Err(refuse(ViewError::Malformed(e))),
            };
            let shares: Vec<u16> = shares
                .into_iter()
                .take(MAX_PANES + 1)
                .map(|d| {
                    d.as_int()
                        .ok()
                        .and_then(|n| u16::try_from(n).ok())
                        .unwrap_or(0)
                })
                .collect();
            spec.split = SplitDecl { axis, shares };
        }
    }
    if let Some(lens) = get_string(&map, "lens") {
        spec.lens_hint = Some(LensName::new(&lens).map_err(refuse)?);
    }
    let keys = match array_of(&map, "keys") {
        Ok(keys) => keys.unwrap_or_default(),
        Err(e) => return Err(refuse(ViewError::Malformed(e))),
    };
    for key in keys.into_iter().take(MAX_ACTIONS) {
        let Some(key) = key.try_cast::<Map>() else {
            return Err(refuse(malformed("a key is a map")));
        };
        match (get_string(&key, "key"), get_string(&key, "action")) {
            (Some(k), Some(a)) => spec.keys.push(KeyHint::new(k, a)),
            _ => return Err(refuse(malformed("a key has `key` and `action`"))),
        }
    }
    Ok(spec)
}

/// The pane kind a script names; `None` for one this build does not know.
fn pane_kind(name: &str) -> Option<PaneKind> {
    match name {
        "list" => Some(PaneKind::List),
        "table" => Some(PaneKind::Table),
        "text" => Some(PaneKind::Text),
        "key_value" | "keyvalue" | "kv" => Some(PaneKind::KeyValue),
        "rows" => Some(PaneKind::Rows),
        _ => None,
    }
}

fn role(name: Option<&str>) -> StyleRole {
    match name {
        Some("muted") => StyleRole::Muted,
        Some("accent") => StyleRole::Accent,
        Some("ok") => StyleRole::Ok,
        Some("warn") => StyleRole::Warn,
        Some("error") => StyleRole::Error,
        Some("heading") => StyleRole::Heading,
        Some("code") => StyleRole::Code,
        // An unknown role draws as plain.
        _ => StyleRole::Plain,
    }
}

/// One span: text, a number or a `#{ text, role }` map.
fn span(value: &Dynamic) -> Result<StyledSpan, String> {
    if value.is_string() {
        let text = value.clone().into_string().unwrap_or_default();
        return Ok(StyledSpan::new(text, StyleRole::Plain));
    }
    if value.is_int() || value.is_float() || value.is_bool() || value.is_char() {
        return Ok(StyledSpan::new(value.to_string(), StyleRole::Plain));
    }
    if let Some(map) = value.read_lock::<Map>() {
        let text = match map.get("text") {
            Some(t) if t.is_string() => t.clone().into_string().unwrap_or_default(),
            Some(t) if t.is_int() || t.is_float() || t.is_bool() || t.is_char() => t.to_string(),
            _ => return Err("a span map has a `text`".to_owned()),
        };
        return Ok(StyledSpan::new(
            text,
            role(get_string(&map, "role").as_deref()),
        ));
    }
    Err("a line is text, a `#{ text, role }` map or an array of them".to_owned())
}

/// One line: a span, or an array of spans. `()` is an empty line.
fn line(value: &Dynamic) -> Result<StyledLine, String> {
    if value.is_unit() {
        return Ok(StyledLine::default());
    }
    if let Some(arr) = value.read_lock::<Array>() {
        let spans = arr
            .iter()
            .take(MAX_SPANS + 1)
            .map(span)
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(StyledLine { spans });
    }
    Ok(StyledLine {
        spans: vec![span(value)?],
    })
}

fn lines(map: &Map, key: &str) -> Result<Vec<StyledLine>, String> {
    array_of(map, key)?
        .unwrap_or_default()
        .iter()
        .take(MAX_ROWS + 1)
        .map(line)
        .collect()
}

/// One pane of a model.
fn pane(value: Dynamic) -> Result<PaneModel, String> {
    let Some(map) = value.try_cast::<Map>() else {
        return Err("a pane is a map".to_owned());
    };
    let Some(kind) = get_string(&map, "kind") else {
        return Err("a pane has no `kind`".to_owned());
    };
    let title = get_string(&map, "title");
    let Some(known) = pane_kind(&kind) else {
        return Ok(PaneModel::Unsupported { title, kind });
    };
    let mut model = match known {
        PaneKind::List => PaneModel::list(lines(&map, "rows")?),
        PaneKind::Text => PaneModel::text(lines(&map, "lines")?),
        PaneKind::Table => {
            let columns = array_of(&map, "columns")?
                .unwrap_or_default()
                .into_iter()
                .take(MAX_COLUMNS + 1)
                .map(column)
                .collect::<Result<Vec<_>, _>>()?;
            let rows = array_of(&map, "rows")?
                .unwrap_or_default()
                .into_iter()
                .take(MAX_ROWS + 1)
                .map(|row| {
                    let Some(cells) = row.try_cast::<Array>() else {
                        return Err("a table row is an array of cells".to_owned());
                    };
                    cells.iter().take(MAX_COLUMNS + 1).map(line).collect()
                })
                .collect::<Result<Vec<Vec<StyledLine>>, String>>()?;
            PaneModel::table(columns, rows)
        }
        PaneKind::KeyValue => {
            let pairs = array_of(&map, "pairs")?
                .unwrap_or_default()
                .into_iter()
                .take(MAX_ROWS + 1)
                .map(pair)
                .collect::<Result<Vec<_>, _>>()?;
            PaneModel::key_value(pairs)
        }
        PaneKind::Rows => PaneModel::Rows(rows_pane(&map)?),
        // `PaneKind` is open: a kind added to it later has no reader here.
        #[allow(unreachable_patterns)]
        _ => return Ok(PaneModel::Unsupported { title, kind }),
    };
    set_title(&mut model, title);
    Ok(model)
}

fn set_title(model: &mut PaneModel, new: Option<String>) {
    match model {
        PaneModel::List { title, .. }
        | PaneModel::Table { title, .. }
        | PaneModel::Text { title, .. }
        | PaneModel::KeyValue { title, .. }
        | PaneModel::Unsupported { title, .. } => *title = new,
        PaneModel::Rows(r) => r.title = new,
        // A kind a newer core adds keeps the title it was read with.
        #[allow(unreachable_patterns)]
        _ => {}
    }
}

/// A `rows` pane: its columns (none for a list), rows and empty line.
fn rows_pane(map: &Map) -> Result<RowsPane, String> {
    let columns = array_of(map, "columns")?
        .unwrap_or_default()
        .into_iter()
        .take(MAX_COLUMNS + 1)
        .map(column)
        .collect::<Result<Vec<_>, _>>()?;
    let rows = array_of(map, "rows")?
        .unwrap_or_default()
        .into_iter()
        .take(MAX_ROWS + 1)
        .map(row_decl)
        .collect::<Result<Vec<_>, _>>()?;
    let mut pane = RowsPane::table(columns, rows);
    pane.empty = match map.get("empty") {
        None => None,
        Some(d) if d.is_unit() => None,
        Some(d) => Some(line(d)?),
    };
    Ok(pane)
}

/// Text of a scalar a script may use as a key or a ref: a string or a
/// number; `None` for anything else. At most `max + 1` bytes are kept, so
/// the clamp still sees an over-long one.
fn scalar_text(value: Option<&Dynamic>, max: usize) -> Option<String> {
    let value = value?;
    let mut text = if value.is_string() {
        value.clone().into_string().ok()?
    } else if value.is_int() {
        value.to_string()
    } else {
        return None;
    };
    if text.len() > max + 1 {
        let mut at = max + 1;
        while at > 0 && !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
    }
    Some(text)
}

/// One row of a `rows` pane: `#{ key, cells | line, entity, actions }`.
fn row_decl(value: Dynamic) -> Result<RowDecl, String> {
    let Some(map) = value.try_cast::<Map>() else {
        return Err("a `rows` row is a `#{ key, cells, entity, actions }` map".to_owned());
    };
    // A key that is no text is a missing key: the clamp counts it.
    let key = scalar_text(map.get("key"), MAX_ROW_KEY).unwrap_or_default();
    let cells = match (array_of(&map, "cells")?, map.get("line")) {
        (Some(cells), _) => cells
            .iter()
            .take(MAX_COLUMNS + 1)
            .map(line)
            .collect::<Result<Vec<_>, _>>()?,
        (None, Some(l)) => vec![line(l)?],
        (None, None) => Vec::new(),
    };
    let mut row = RowDecl::new(key, cells);
    // An entity that is no text is a bad ref: kept as text the clamp drops.
    row.entity = match map.get("entity") {
        None => None,
        Some(d) if d.is_unit() => None,
        Some(d) => Some(scalar_text(Some(d), MAX_ENTITY_BYTES).unwrap_or_default()),
    };
    row.actions = array_of(&map, "actions")?
        .unwrap_or_default()
        .into_iter()
        .take(MAX_ACTIONS + 1)
        // An id that is no text cannot name an action: the clamp drops
        // and counts it.
        .map(|d| ActionId(d.into_string().unwrap_or_default()))
        .collect();
    Ok(row)
}

/// A table column: its header, or `#{ header, align }`.
fn column(value: Dynamic) -> Result<Column, String> {
    if value.is_string() {
        return Ok(Column::new(value.into_string().unwrap_or_default()));
    }
    let Some(map) = value.try_cast::<Map>() else {
        return Err("a column is its header or a `#{ header, align }` map".to_owned());
    };
    let mut column = Column::new(get_string(&map, "header").unwrap_or_default());
    match get_string(&map, "align").as_deref() {
        Some("right") => column.align = Some(Align::Right),
        Some("left") => column.align = Some(Align::Left),
        _ => {}
    }
    Ok(column)
}

/// A key/value pair: `[ label, line ]` or `#{ label, value }`.
fn pair(value: Dynamic) -> Result<(String, StyledLine), String> {
    const WHAT: &str = "a pair is `[ label, value ]` or a `#{ label, value }` map";
    if let Some(arr) = value.read_lock::<Array>() {
        let label = arr
            .first()
            .and_then(|d| d.clone().into_string().ok())
            .ok_or(WHAT)?;
        let value = arr.get(1).map(line).transpose()?.unwrap_or_default();
        return Ok((label, value));
    }
    let Some(map) = value.try_cast::<Map>() else {
        return Err(WHAT.to_owned());
    };
    let label = get_string(&map, "label").ok_or(WHAT)?;
    let value = map.get("value").map(line).transpose()?.unwrap_or_default();
    Ok((label, value))
}

fn action(value: Dynamic) -> Result<ActionDecl, String> {
    let Some(map) = value.try_cast::<Map>() else {
        return Err("an action is a map".to_owned());
    };
    let id = get_string(&map, "id").ok_or("an action has no `id`")?;
    let label = get_string(&map, "label").unwrap_or_else(|| id.clone());
    let mut decl = ActionDecl::new(id, label);
    let enabled = map.get("enabled").and_then(|d| d.as_bool().ok());
    let reason = get_string(&map, "reason");
    if enabled == Some(false) {
        decl.enabled = false;
        decl.reason = reason;
    }
    Ok(decl)
}

/// The model a script returned, at `rev`.
fn parse_model(value: Dynamic, rev: u64) -> Result<ViewModel, String> {
    let Some(map) = value.try_cast::<Map>() else {
        return Err("the model must be a map".to_owned());
    };
    let Some(panes) = array_of(&map, "panes")? else {
        return Err("the model has no `panes`".to_owned());
    };
    let panes = panes
        .into_iter()
        .take(MAX_PANES + 1)
        .map(pane)
        .collect::<Result<Vec<_>, _>>()?;
    let mut model = ViewModel::new(rev, panes);
    model.actions = array_of(&map, "actions")?
        .unwrap_or_default()
        .into_iter()
        .take(MAX_ACTIONS + 1)
        .map(action)
        .collect::<Result<Vec<_>, _>>()?;
    model.status = match map.get("status") {
        None => None,
        Some(d) if d.is_unit() => None,
        Some(d) => Some(line(d)?),
    };
    Ok(model)
}

/// The answer a script gave to an event. `()` is "nothing".
fn parse_response(value: Dynamic, rev: impl FnOnce() -> u64) -> Result<ViewResponse, String> {
    if value.is_unit() {
        return Ok(ViewResponse::default());
    }
    let Some(map) = value.try_cast::<Map>() else {
        return Err("the answer must be a map or ()".to_owned());
    };
    let model = match map.get("model") {
        None => None,
        Some(d) if d.is_unit() => None,
        Some(d) => Some(parse_model(d.clone(), rev())?),
    };
    let effects = array_of(&map, "effects")?
        .unwrap_or_default()
        .into_iter()
        // One past the cap: the clamp counts what it drops.
        .take(MAX_EFFECTS + 1)
        .map(effect)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    Ok(ViewResponse { model, effects })
}

/// The effects of a command's answer (PC3): `()` is "nothing", else a
/// map whose `effects` is an array of effects as `on_view_event` returns
/// them. A `model` in it is ignored (a command has no view).
pub(super) fn parse_effects(value: Dynamic) -> Result<Vec<ViewEffect>, String> {
    if value.is_unit() {
        return Ok(Vec::new());
    }
    let Some(map) = value.try_cast::<Map>() else {
        return Err("the answer must be a map or ()".to_owned());
    };
    Ok(array_of(&map, "effects")?
        .unwrap_or_default()
        .into_iter()
        // One past the cap: the clamp counts what it drops.
        .take(MAX_EFFECTS + 1)
        .map(effect)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect())
}

/// One effect; `Ok(None)` for a kind this build does not know (skipped,
/// never faked).
fn effect(value: Dynamic) -> Result<Option<ViewEffect>, String> {
    let Some(map) = value.try_cast::<Map>() else {
        return Err("an effect is a map".to_owned());
    };
    let kind = get_string(&map, "effect").ok_or("an effect has no `effect`")?;
    Ok(match kind.as_str() {
        "notify" | "notice" => Some(ViewEffect::Notify(
            get_string(&map, "text").unwrap_or_default(),
        )),
        "recast" | "send_to_recast" => {
            let request = match map.get("request") {
                Some(d) if d.is_blob() => d.clone().into_blob().unwrap_or_default(),
                Some(d) if d.is_string() => {
                    d.clone().into_string().unwrap_or_default().into_bytes()
                }
                _ => return Err("a recast effect has a `request` (text or a blob)".to_owned()),
            };
            Some(ViewEffect::SendToRecast(RecastRequest {
                request,
                host: get_string(&map, "host").unwrap_or_default(),
                port: get_int(&map, "port")
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or(0),
                tls: map
                    .get("tls")
                    .and_then(|d| d.as_bool().ok())
                    .unwrap_or(false),
            }))
        }
        "open_exchange" => Some(ViewEffect::OpenExchange(HistoryId(
            get_int(&map, "id").unwrap_or(0),
        ))),
        "finding" => Some(ViewEffect::EmitFinding(PluginFinding {
            title: get_string(&map, "title").unwrap_or_default(),
            severity: parse_severity(&get_string(&map, "severity").unwrap_or_default()),
            detail: get_string(&map, "detail").unwrap_or_default(),
            side: FindingSide::Request,
            span: None,
        })),
        _ => None,
    })
}
