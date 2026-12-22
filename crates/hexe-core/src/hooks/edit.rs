//! Toggling a hook in the user's file without rewriting it: only that
//! hook's `enabled` value changes (comments, order, spacing and every other
//! key are kept byte for byte).

use toml_edit::{DocumentMut, Item, Table, Value};

use super::{HookError, HookFile, MAX_FILE};

/// Sets `enabled` of hook `id` to `on` in a hooks file's `text`, through
/// `toml_edit` so the rest of the file stays as written. A hook with no
/// `enabled` key gains `enabled = <on>` at the end of its table. The result
/// is checked like [`HookFile::from_toml`] (a `script` by its name only:
/// nothing is read or compiled) before it is returned, so a file
/// that would not load is never produced.
pub fn set_enabled_in_toml(text: &str, id: &str, on: bool) -> Result<String, HookError> {
    if text.len() > MAX_FILE {
        return Err(HookError::TooLarge);
    }
    // The file must load as it is: a toggle is never the edit that hides
    // (or "fixes") another problem in it.
    HookFile::from_toml_in(text, &super::script::NamesOnly)?;
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| HookError::Parse(e.to_string()))?;
    let found = match doc.get_mut("hook") {
        Some(Item::ArrayOfTables(tables)) => tables
            .iter_mut()
            .find(|t| t.get("id").and_then(Item::as_str) == Some(id))
            .map(|t| set_in_table(t, on))
            .is_some(),
        Some(Item::Value(Value::Array(array))) => array
            .iter_mut()
            .filter_map(Value::as_inline_table_mut)
            .find(|t| t.get("id").and_then(Value::as_str) == Some(id))
            .map(|t| match t.get_mut("enabled") {
                Some(v) => replace_bool(v, on),
                None => {
                    t.insert("enabled", Value::from(on));
                }
            })
            .is_some(),
        _ => false,
    };
    if !found {
        return Err(HookError::NoSuchHook(id.chars().take(64).collect()));
    }
    let out = doc.to_string();
    HookFile::from_toml_in(&out, &super::script::NamesOnly)?;
    Ok(out)
}

/// Sets `enabled` in a `[[hook]]` table, keeping the value's decor (the
/// spacing and a trailing comment).
fn set_in_table(table: &mut Table, on: bool) {
    match table.get_mut("enabled").and_then(Item::as_value_mut) {
        Some(v) => replace_bool(v, on),
        None => {
            table.insert("enabled", toml_edit::value(on));
        }
    }
}

fn replace_bool(v: &mut Value, on: bool) {
    let decor = v.decor().clone();
    *v = Value::from(on);
    *v.decor_mut() = decor;
}

/// The `[[hook]]` tables of `doc`, or why the file cannot be edited as
/// tables (hooks written as an inline array `hook = [{ … }]`).
fn tables(doc: &mut DocumentMut) -> Result<&mut toml_edit::ArrayOfTables, HookError> {
    if doc.get("hook").is_none() {
        doc.insert("hook", Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    }
    match doc.get_mut("hook") {
        Some(Item::ArrayOfTables(t)) => Ok(t),
        _ => Err(HookError::Unsupported(
            "the file writes its hooks as an inline array; edit it by hand".to_owned(),
        )),
    }
}

/// Parses `text` for an edit: it must load as it is (an edit never hides
/// or "fixes" another problem in it).
fn open(text: &str) -> Result<DocumentMut, HookError> {
    if text.len() > MAX_FILE {
        return Err(HookError::TooLarge);
    }
    HookFile::from_toml_in(text, &super::script::NamesOnly)?;
    text.parse()
        .map_err(|e: toml_edit::TomlError| HookError::Parse(e.to_string()))
}

/// The edited document as text, checked to load (MR: a rule that would
/// not load is never written).
fn close(doc: &DocumentMut) -> Result<String, HookError> {
    let out = doc.to_string();
    if out.len() > MAX_FILE {
        return Err(HookError::TooLarge);
    }
    HookFile::from_toml_in(&out, &super::script::NamesOnly)?;
    Ok(out)
}

fn position(tables: &toml_edit::ArrayOfTables, id: &str) -> Option<usize> {
    tables
        .iter()
        .position(|t| t.get("id").and_then(Item::as_str) == Some(id))
}

/// Writes `rule` into a hooks file's `text` (MR): over the hook `replace`
/// names, in its place and keeping the comments before it, else at the
/// end. The rest of the file stays as written; the result is checked to
/// load. `replace` naming no hook is [`HookError::NoSuchHook`]; a new id
/// already in the file is refused by the check (`the id is used twice`).
pub fn upsert_hook_in_toml(
    text: &str,
    rule: &super::rules::RuleSpec,
    replace: Option<&str>,
) -> Result<String, HookError> {
    let mut doc = open(text)?;
    let all = tables(&mut doc)?;
    let mut table = rule.to_table();
    match replace {
        Some(old) => {
            let at = position(all, old)
                .ok_or_else(|| HookError::NoSuchHook(old.chars().take(64).collect()))?;
            let Some(slot) = all.get_mut(at) else {
                return Err(HookError::NoSuchHook(old.chars().take(64).collect()));
            };
            *table.decor_mut() = slot.decor().clone();
            if let Some(p) = slot.position() {
                table.set_position(p);
            }
            *slot = table;
        }
        None => all.push(table),
    }
    close(&doc)
}

/// Removes hook `id` from a hooks file's `text`, the rest kept as written.
pub fn remove_hook_in_toml(text: &str, id: &str) -> Result<String, HookError> {
    let mut doc = open(text)?;
    let all = tables(&mut doc)?;
    let at =
        position(all, id).ok_or_else(|| HookError::NoSuchHook(id.chars().take(64).collect()))?;
    all.remove(at);
    close(&doc)
}

/// Swaps hooks `id` and `other` in a hooks file's `text` (a rule moved up
/// or down past its neighbour; hooks run in file order). Each keeps the
/// comments before it.
pub fn move_hook_in_toml(text: &str, id: &str, other: &str) -> Result<String, HookError> {
    let mut doc = open(text)?;
    let all = tables(&mut doc)?;
    let missing = |x: &str| HookError::NoSuchHook(x.chars().take(64).collect());
    let a = position(all, id).ok_or_else(|| missing(id))?;
    let b = position(all, other).ok_or_else(|| missing(other))?;
    let (Some(ta), Some(tb)) = (all.get(a).cloned(), all.get(b).cloned()) else {
        return Err(missing(id));
    };
    // Each table takes the other's place in the document (its position
    // orders it on output); its comments travel with it.
    let place = |mut t: Table, at: Option<usize>| {
        if let Some(p) = at {
            t.set_position(p);
        }
        t
    };
    let (pa, pb) = (ta.position(), tb.position());
    if let Some(slot) = all.get_mut(a) {
        *slot = place(tb, pa);
    }
    if let Some(slot) = all.get_mut(b) {
        *slot = place(ta, pb);
    }
    close(&doc)
}
