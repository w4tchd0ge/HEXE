//! Process-lifetime copies of plugin operations' argument specs (TX-T10).
//!
//! A built-in operation's [`ArgSpec`]s are `'static`; the front end's
//! argument form keeps them as such. A plugin operation's are the plugin's
//! (a native plugin's may be borrowed from it, a script's are built at
//! load), so the registry copies them here once and hands out the copy
//! ([`OpDef::static_args`](crate::ops::OpDef::static_args)). Each distinct
//! text, choice list, format list and argument list is stored once, so
//! loading, reloading or enabling the same plugin again takes nothing more;
//! the whole store is capped at [`MAX_INTERNED`] bytes, past which a
//! registration is refused.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use crate::ops::{ArgKind, ArgSpec, ByteFormat, Choice};

/// Most bytes the store holds for the life of the process.
pub const MAX_INTERNED: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct Pool {
    strings: HashSet<&'static str>,
    choices: HashMap<Vec<(String, String)>, &'static [Choice<'static>]>,
    formats: HashMap<Vec<ByteFormat>, &'static [ByteFormat]>,
    args: HashMap<String, &'static [ArgSpec<'static>]>,
    /// The item kinds of list and table arguments (PC2).
    kinds: HashMap<String, &'static ArgKind<'static>>,
    bytes: usize,
}

static POOL: Mutex<Option<Pool>> = Mutex::new(None);

impl Pool {
    fn take(&mut self, n: usize) -> Option<()> {
        let next = self.bytes.checked_add(n)?;
        (next <= MAX_INTERNED).then(|| self.bytes = next)
    }

    fn str(&mut self, text: &str) -> Option<&'static str> {
        if let Some(s) = self.strings.get(text) {
            return Some(s);
        }
        self.take(text.len().max(1))?;
        // Leaked on purpose, once per distinct text, bounded by MAX_INTERNED.
        let s: &'static str = Box::leak(text.to_owned().into_boxed_str());
        self.strings.insert(s);
        Some(s)
    }

    fn choices(&mut self, list: &[Choice<'_>]) -> Option<&'static [Choice<'static>]> {
        let key: Vec<(String, String)> = list
            .iter()
            .map(|c| (c.value.to_owned(), c.label.to_owned()))
            .collect();
        if let Some(found) = self.choices.get(&key) {
            return Some(found);
        }
        let mut out = Vec::with_capacity(list.len());
        for c in list {
            out.push(Choice {
                value: self.str(c.value)?,
                label: self.str(c.label)?,
            });
        }
        self.take(std::mem::size_of_val(out.as_slice()))?;
        let leaked: &'static [Choice<'static>] = Box::leak(out.into_boxed_slice());
        self.choices.insert(key, leaked);
        Some(leaked)
    }

    fn formats(&mut self, list: &[ByteFormat]) -> Option<&'static [ByteFormat]> {
        if let Some(found) = self.formats.get(list) {
            return Some(found);
        }
        self.take(std::mem::size_of_val(list))?;
        let leaked: &'static [ByteFormat] = Box::leak(list.to_vec().into_boxed_slice());
        self.formats.insert(list.to_vec(), leaked);
        Some(leaked)
    }

    /// The item kind of a list or a table, stored once per distinct kind.
    /// `None` also for an item that is itself a list or a table (the
    /// registry refuses those before anything is stored).
    fn item(&mut self, k: &ArgKind<'_>) -> Option<&'static ArgKind<'static>> {
        if matches!(k, ArgKind::List { .. } | ArgKind::Map { .. }) {
            return None;
        }
        let key = format!("{k:?}");
        if let Some(found) = self.kinds.get(&key) {
            return Some(found);
        }
        let kind = self.kind(k)?;
        self.take(
            key.len()
                .saturating_add(std::mem::size_of::<ArgKind<'static>>()),
        )?;
        let leaked: &'static ArgKind<'static> = Box::leak(Box::new(kind));
        self.kinds.insert(key, leaked);
        Some(leaked)
    }

    fn kind(&mut self, k: &ArgKind<'_>) -> Option<ArgKind<'static>> {
        Some(match *k {
            ArgKind::Text { max, default } => ArgKind::Text {
                max,
                default: self.str(default)?,
            },
            ArgKind::Bool { default } => ArgKind::Bool { default },
            ArgKind::Int { min, max, default } => ArgKind::Int { min, max, default },
            ArgKind::Choice { choices, default } => ArgKind::Choice {
                choices: self.choices(choices)?,
                default: self.str(default)?,
            },
            ArgKind::Bytes {
                max,
                formats,
                default_format,
                default,
            } => ArgKind::Bytes {
                max,
                formats: self.formats(formats)?,
                default_format,
                default: self.str(default)?,
            },
            ArgKind::Toggle {
                options,
                default_option,
                max,
                default,
            } => ArgKind::Toggle {
                options: self.choices(options)?,
                default_option: self.str(default_option)?,
                max,
                default: self.str(default)?,
            },
            ArgKind::Float { min, max, default } => ArgKind::Float { min, max, default },
            ArgKind::Path { dir, default } => ArgKind::Path {
                dir,
                default: self.str(default)?,
            },
            ArgKind::List { item, max_items } => ArgKind::List {
                item: self.item(item)?,
                max_items,
            },
            ArgKind::Map { value, max_entries } => ArgKind::Map {
                value: self.item(value)?,
                max_entries,
            },
        })
    }

    fn arg(&mut self, a: &ArgSpec<'_>) -> Option<ArgSpec<'static>> {
        let kind = self.kind(&a.kind)?;
        Some(ArgSpec {
            key: self.str(a.key)?,
            label: self.str(a.label)?,
            help: self.str(a.help)?,
            secret: a.secret,
            required: a.required,
            random_len: a.random_len,
            kind,
        })
    }
}

/// `text` for the life of the process, or `None` once the store is full.
pub(super) fn intern_str(text: &str) -> Option<&'static str> {
    let mut guard = POOL.lock().unwrap_or_else(PoisonError::into_inner);
    guard.get_or_insert_with(Pool::default).str(text)
}

/// An argument kind for the life of the process, or `None` once the store
/// is full.
pub(super) fn intern_kind(kind: &ArgKind<'_>) -> Option<ArgKind<'static>> {
    let mut guard = POOL.lock().unwrap_or_else(PoisonError::into_inner);
    guard.get_or_insert_with(Pool::default).kind(kind)
}

/// `args` for the life of the process, or `None` once the store is full.
pub(super) fn intern_args(args: &[ArgSpec<'_>]) -> Option<&'static [ArgSpec<'static>]> {
    // `Debug` covers every field of every spec: equal text, equal specs.
    let key = format!("{args:?}");
    let mut guard = POOL.lock().unwrap_or_else(PoisonError::into_inner);
    let pool = guard.get_or_insert_with(Pool::default);
    if let Some(found) = pool.args.get(&key) {
        return Some(found);
    }
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        out.push(pool.arg(a)?);
    }
    pool.take(
        key.len()
            .saturating_add(std::mem::size_of_val(out.as_slice())),
    )?;
    let leaked: &'static [ArgSpec<'static>] = Box::leak(out.into_boxed_slice());
    pool.args.insert(key, leaked);
    Some(leaked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_specs_are_stored_once() {
        let owned = String::from("a label");
        let spec = [ArgSpec {
            key: "k",
            label: owned.as_str(),
            help: "h",
            secret: false,
            required: false,
            random_len: None,
            kind: ArgKind::Text {
                max: 8,
                default: "",
            },
        }];
        let a = intern_args(&spec).expect("room");
        let b = intern_args(&spec).expect("room");
        assert!(std::ptr::eq(a, b));
        assert_eq!(a[0].label, "a label");
    }
}
