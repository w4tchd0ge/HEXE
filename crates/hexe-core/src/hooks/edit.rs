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
