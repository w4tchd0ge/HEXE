//! Named variables with scopes (P0.2): the store behind `{{name}}`
//! substitution on send.
//!
//! The substitution itself is the shared send engine's
//! ([`crate::send::Vars`]: raw-byte `{{name}}` interpolation, unknown names
//! left verbatim, a value with a line break refused in a request head). This
//! module adds what was missing: variables that **persist** and have a
//! **scope**.
//!
//! - **global**: the user's own (`<config>/variables.toml`), every project;
//! - **project**: this engagement's (`<project>/variables.toml`);
//! - **target**: bound to one origin (`https://api.example.com`), in either
//!   file.
//!
//! The narrowest scope wins: target over project over global (and, within a
//! scope, the project file over the global file). [`VarStore::resolve`]
//! flattens the scopes for one target into a [`Vars`] namespace, with the
//! engine's own `target.*` names seeded last so a file cannot shadow them.
//!
//! Where a send fills them is gated (QA-2431, [`UserVars`]): an untargeted
//! variable (a file's `[vars]`) only into a request whose connection target
//! is in the project scope (read strictly); a target table only into a
//! request to its own origin, in scope or not. A scanner check never reads
//! them (only the user's base request is filled), and a redirect hop to
//! another origin is filled again for that origin from the request as
//! written.
//!
//! The file format is plain TOML, readable and diffable:
//!
//! ```toml
//! [vars]
//! base = "https://staging.example.com"
//!
//! [target."https://api.example.com"]
//! token = "eyJ…"
//! ```
//!
//! Unknown keys are refused (positioned `toml` errors); a hostile or huge
//! file never panics and is capped before parsing.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use crate::http::HttpMessage;
use crate::net::Target;
use crate::send::{placeholders, Placeholder, Vars};

/// Largest variables file read.
pub const MAX_FILE: usize = 256 * 1024;
/// Most variables one file may hold (all its tables together).
pub const MAX_VARS: usize = 1024;
/// Longest variable name.
pub const MAX_NAME: usize = 64;
/// Longest variable value, in bytes.
pub const MAX_VALUE: usize = 64 * 1024;

/// Name prefixes the engine binds itself; a file may not define them.
/// `oast.` is the scanner's Oracle payload namespace (`{{oast.host}}`, M8): a
/// user variable of that name could fill a payload placeholder left unfilled
/// while Oracle is off, so it is refused like the others.
const RESERVED_PREFIXES: [&str; 3] = ["target.", "payload.", "oast."];

/// Why a variables file or an edit was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VarError {
    /// The file is larger than [`MAX_FILE`].
    #[error("the variables file is larger than {kib} KiB", kib = MAX_FILE / 1024)]
    TooLarge,
    /// Not valid TOML, or an unknown key (the `toml` error, positioned).
    #[error("{0}")]
    Parse(String),
    /// More than [`MAX_VARS`] variables.
    #[error("more than {MAX_VARS} variables")]
    TooMany,
    /// A name that cannot be written as `{{name}}`.
    #[error("`{0}` is not a variable name (letters, digits, `_`, `-`, `.`; at most {MAX_NAME})")]
    BadName(String),
    /// A name the engine binds itself (`target.host`, `payload.raw`).
    #[error("`{0}` is set by HEXE and cannot be defined")]
    Reserved(String),
    /// A value longer than [`MAX_VALUE`].
    #[error("the value of `{0}` is larger than {kib} KiB", kib = MAX_VALUE / 1024)]
    ValueTooLarge(String),
    /// A target key that is not an origin (`https://host[:port]`).
    #[error("`{0}` is not an origin (https://host or http://host:port)")]
    BadTarget(String),
    /// The file of the scope an edit goes to did not load, so writing the
    /// scope would replace what the file holds (QA-2429).
    #[error("variables.toml did not load · fix it, then Reload")]
    NotLoaded,
}

/// Checks a variable name: 1 to [`MAX_NAME`] of letters, digits, `_`, `-`
/// and `.`, starting with a letter or `_`, and not one of the engine's own.
pub fn check_name(name: &str) -> Result<(), VarError> {
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !first_ok || !rest_ok || name.len() > MAX_NAME {
        return Err(VarError::BadName(name.chars().take(80).collect()));
    }
    if RESERVED_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return Err(VarError::Reserved(name.to_owned()));
    }
    Ok(())
}

/// The canonical key of a target table: the origin as [`Target`] prints it
/// (`https://host`, default ports left out), lower case.
pub fn target_key(target: &Target) -> String {
    target.to_string().to_ascii_lowercase()
}

/// Normalises a target key as written in a file (`HTTPS://Host/` →
/// `https://host`); refuses anything that is not `scheme://authority`.
fn normalise_key(key: &str) -> Result<String, VarError> {
    let bad = || VarError::BadTarget(key.chars().take(80).collect());
    let k = key.trim().trim_end_matches('/').to_ascii_lowercase();
    let (scheme, authority) = k.split_once("://").ok_or_else(bad)?;
    let default_port = match scheme {
        "http" => 80,
        "https" => 443,
        _ => return Err(bad()),
    };
    if authority.contains('/') || authority.contains(char::is_whitespace) {
        return Err(bad());
    }
    let (host, port) =
        crate::net::parse_authority(authority.as_bytes(), default_port).ok_or_else(bad)?;
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Ok(if port == default_port {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    })
}

/// An origin as [`target_key`] prints it, from text as a file has it;
/// `None` when it is not `scheme://host[:port]`.
pub(crate) fn normalise_origin(text: &str) -> Option<String> {
    normalise_key(text).ok()
}

/// One variables file: the scope-wide variables and the per-target ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VarFile {
    /// Variables of the file's scope (global or project).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vars: BTreeMap<String, String>,
    /// Variables bound to one origin, by its key ([`target_key`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub target: BTreeMap<String, BTreeMap<String, String>>,
}

impl VarFile {
    /// Reads a variables file: capped, unknown keys refused, every name and
    /// value checked, target keys normalised.
    pub fn from_toml(text: &str) -> Result<Self, VarError> {
        if text.len() > MAX_FILE {
            return Err(VarError::TooLarge);
        }
        let raw: VarFile = toml::from_str(text).map_err(|e| VarError::Parse(e.to_string()))?;
        let mut out = VarFile::default();
        let mut count = 0usize;
        let mut check = |name: &str, value: &str| -> Result<(), VarError> {
            count += 1;
            if count > MAX_VARS {
                return Err(VarError::TooMany);
            }
            check_name(name)?;
            if value.len() > MAX_VALUE {
                return Err(VarError::ValueTooLarge(name.to_owned()));
            }
            Ok(())
        };
        for (name, value) in raw.vars {
            check(&name, &value)?;
            out.vars.insert(name, value);
        }
        for (key, vars) in raw.target {
            let key = normalise_key(&key)?;
            let table = out.target.entry(key).or_default();
            for (name, value) in vars {
                check(&name, &value)?;
                table.insert(name, value);
            }
        }
        Ok(out)
    }

    /// The file as TOML (names sorted, so a rewrite diffs cleanly).
    pub fn to_toml(&self) -> String {
        // Serialising string maps cannot fail; an empty file is the fallback.
        toml::to_string(self).unwrap_or_default()
    }

    /// True when the file defines nothing.
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty() && self.target.values().all(BTreeMap::is_empty)
    }

    /// Sets `name` in the file's own scope, or in `target`'s table. A set
    /// that would make the file too large to read back ([`MAX_FILE`]) is
    /// refused and changes nothing (CRASHFILES-7).
    pub fn set(
        &mut self,
        target: Option<&Target>,
        name: &str,
        value: &str,
    ) -> Result<(), VarError> {
        check_name(name)?;
        if value.len() > MAX_VALUE {
            return Err(VarError::ValueTooLarge(name.to_owned()));
        }
        let key = target.map(target_key);
        let exists = match &key {
            Some(k) => self.target.get(k).is_some_and(|t| t.contains_key(name)),
            None => self.vars.contains_key(name),
        };
        let count: usize = self.vars.len() + self.target.values().map(BTreeMap::len).sum::<usize>();
        if !exists && count >= MAX_VARS {
            return Err(VarError::TooMany);
        }
        let mut next = self.clone();
        let table = match key {
            Some(k) => next.target.entry(k).or_default(),
            None => &mut next.vars,
        };
        table.insert(name.to_owned(), value.to_owned());
        if next.to_toml().len() > MAX_FILE {
            return Err(VarError::TooLarge);
        }
        *self = next;
        Ok(())
    }

    /// Removes `name` from the file's own scope, or from `target`'s table
    /// (an emptied target table goes too). True if it was there.
    pub fn remove(&mut self, target: Option<&Target>, name: &str) -> bool {
        match target {
            None => self.vars.remove(name).is_some(),
            Some(t) => {
                let key = target_key(t);
                let Some(table) = self.target.get_mut(&key) else {
                    return false;
                };
                let was = table.remove(name).is_some();
                if table.is_empty() {
                    self.target.remove(&key);
                }
                was
            }
        }
    }
}

/// Where a variable is defined, widest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VarScope {
    /// The user's variables file, every project.
    Global,
    /// The user's file, bound to the target.
    GlobalTarget,
    /// The project's variables file.
    Project,
    /// The project's file, bound to the target.
    ProjectTarget,
}

impl VarScope {
    /// `global`, `global · target`, `project`, `project · target`.
    pub fn label(self) -> &'static str {
        match self {
            VarScope::Global => "global",
            VarScope::GlobalTarget => "global · target",
            VarScope::Project => "project",
            VarScope::ProjectTarget => "project · target",
        }
    }
}

/// One variable as the inspection view lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarEntry {
    /// The name (`{{name}}`).
    pub name: String,
    /// The value.
    pub value: String,
    /// Where it is defined.
    pub scope: VarScope,
    /// A narrower scope defines the same name, so this value is not used.
    pub shadowed: bool,
}

/// The variables of every scope: the user's file and the project's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VarStore {
    /// The user's variables (`<config>/variables.toml`).
    pub global: VarFile,
    /// The project's variables (`<project>/variables.toml`).
    pub project: VarFile,
}

impl VarStore {
    /// The store's layers for `target`, widest first.
    fn layers(&self, target: Option<&Target>) -> Vec<(VarScope, &BTreeMap<String, String>)> {
        let key = target.map(target_key);
        let mut out = vec![(VarScope::Global, &self.global.vars)];
        if let Some(t) = key.as_ref().and_then(|k| self.global.target.get(k)) {
            out.push((VarScope::GlobalTarget, t));
        }
        out.push((VarScope::Project, &self.project.vars));
        if let Some(t) = key.as_ref().and_then(|k| self.project.target.get(k)) {
            out.push((VarScope::ProjectTarget, t));
        }
        // Target scopes are narrower than both file scopes.
        out.sort_by_key(|(scope, _)| match scope {
            VarScope::Global => 0,
            VarScope::Project => 1,
            VarScope::GlobalTarget => 2,
            VarScope::ProjectTarget => 3,
        });
        out
    }

    /// Every scope for `target` flattened, the narrowest winning, then the
    /// engine's `target.*`, whatever the project scope says. Only for a
    /// reader the user named the host for (a `host`-filtered hook, P0.3);
    /// a send fills through [`UserVars`], which gates the untargeted
    /// scopes on the project scope (QA-2431).
    pub fn resolve(&self, target: &Target) -> Vars {
        let mut vars = self.resolve_scoped(target, true).vars;
        vars.seed_target(target);
        vars
    }

    /// The user's own names for a send to `target` (no `target.*`): the
    /// target tables always, the untargeted tables (`[vars]` of either
    /// file) only when `untargeted` (the target is in the project scope,
    /// QA-2431). With the untargeted names that were left out.
    pub fn resolve_scoped(&self, target: &Target, untargeted: bool) -> Resolved {
        use std::collections::BTreeSet;
        let mut vars = Vars::new();
        let mut withheld = BTreeSet::new();
        let mut scoped = BTreeSet::new();
        for (scope, layer) in self.layers(Some(target)) {
            let targeted = matches!(scope, VarScope::GlobalTarget | VarScope::ProjectTarget);
            for (name, value) in layer {
                if targeted || untargeted {
                    vars.set(name.clone(), value.clone().into_bytes());
                    withheld.remove(name);
                    if targeted {
                        scoped.remove(name);
                    } else {
                        scoped.insert(name.clone());
                    }
                } else if !vars.contains(name) {
                    withheld.insert(name.clone());
                }
            }
        }
        // Names only another origin's table binds (QA-2492): left as typed
        // here, and said so. Target keys are exact, so a trailing-dot or
        // IP-literal spelling of the same server is another origin too.
        let own = target_key(target);
        let mut elsewhere = BTreeSet::new();
        for file in [&self.global, &self.project] {
            for (key, table) in &file.target {
                if *key == own {
                    continue;
                }
                for name in table.keys() {
                    if !vars.contains(name) && !withheld.contains(name) {
                        elsewhere.insert(name.clone());
                    }
                }
            }
        }
        Resolved {
            vars,
            withheld: withheld.into_iter().collect(),
            elsewhere: elsewhere.into_iter().collect(),
            scoped: scoped.into_iter().collect(),
            why: None,
        }
    }

    /// Every variable that applies to `target` (the target scopes only when
    /// one is given), by name then scope, each marked when a narrower scope
    /// shadows it.
    pub fn entries(&self, target: Option<&Target>) -> Vec<VarEntry> {
        let layers = self.layers(target);
        let mut out = Vec::new();
        for (i, (scope, layer)) in layers.iter().enumerate() {
            for (name, value) in *layer {
                let shadowed = layers
                    .iter()
                    .skip(i + 1)
                    .any(|(_, later)| later.contains_key(name));
                out.push(VarEntry {
                    name: name.clone(),
                    value: value.clone(),
                    scope: *scope,
                    shadowed,
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.scope.cmp(&b.scope)));
        out
    }

    /// True when no scope defines anything.
    pub fn is_empty(&self) -> bool {
        self.global.is_empty() && self.project.is_empty()
    }
}

/// A [`VarStore`] shared between the engine's senders and the UI: readers
/// take a cheap snapshot, a writer swaps the whole store.
#[derive(Debug, Clone, Default)]
pub struct SharedVars(Arc<RwLock<Arc<VarStore>>>);

impl SharedVars {
    /// Wraps a store.
    pub fn new(store: VarStore) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(store))))
    }

    /// The current store.
    pub fn get(&self) -> Arc<VarStore> {
        // A panicking writer cannot leave a half-written `Arc`: recover.
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Replaces the store.
    pub fn set(&self, store: VarStore) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(store);
    }
}

/// The user's variables for one send ([`VarStore::resolve_scoped`]).
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    /// The names that are filled in (no `target.*`).
    pub vars: Vars,
    /// Names defined only in an untargeted table and left out because the
    /// target is not in scope, sorted.
    pub withheld: Vec<String>,
    /// Names bound only in another origin's target table, sorted: not
    /// filled here (QA-2492).
    pub elsewhere: Vec<String>,
    /// The filled names whose value comes from an untargeted table, sorted:
    /// the ones the project scope gates.
    pub scoped: Vec<String>,
    /// Why the untargeted names were left out ([`UserVars::resolve`]).
    pub why: Option<WithheldWhy>,
}

/// Why a `{{name}}` was left as typed (QA-2431), kept on the attempt so the
/// request border says what was true when it was cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WithheldWhy {
    /// The project scope has no enabled include rule: nothing is in scope.
    NoScopeRule,
    /// No include rule names the request's host (scheme, host, port).
    HostOutOfScope,
    /// A rule names the host, but this request is outside it (its path, or
    /// an exclude rule), also when the filled or hooked bytes left the
    /// scope (QA-2491).
    RequestOutOfScope,
    /// The name is bound only in another origin's target table.
    OtherOrigin,
    /// No variable of that name is defined anywhere (UX-01-04): the
    /// placeholder is sent as typed, and the attempt says so.
    Undefined,
}

/// The `{{name}}`s still in `bytes` (after filling) that are not in
/// `left` (left as typed for a reason already given): names nothing
/// defines, in first-use order, each once (UX-01-04). Only names that look
/// like a variable (`[A-Za-z_][A-Za-z0-9_.-]*`) count: a template probe
/// such as `{{7*7}}` is payload text, not a missing variable.
pub fn undefined_in(bytes: &[u8], left: &[String]) -> Vec<String> {
    undefined(placeholders(bytes), left)
}

/// [`undefined_in`] over a request: only names the user wrote
/// ([`HttpMessage::variables`]); one that came with the request is text.
pub fn undefined_in_request(request: &HttpMessage, left: &[String]) -> Vec<String> {
    undefined(request.variables(), left)
}

fn undefined(found: Vec<Placeholder<'_>>, left: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in found {
        if looks_like_a_name(p.name)
            && !left.iter().any(|l| l == p.name)
            && !out.iter().any(|o| o == p.name)
        {
            out.push(p.name.to_owned());
        }
    }
    out
}

/// True for `[A-Za-z_][A-Za-z0-9_.-]*`: what a variable name looks like.
pub(crate) fn looks_like_a_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn has(sorted: &[String], name: &str) -> bool {
    sorted.binary_search_by(|w| w.as_str().cmp(name)).is_ok()
}

impl Resolved {
    /// The withheld names `request` uses as `{{name}}`, in first-use order,
    /// each once: the placeholders a send leaves as typed because of the
    /// scope.
    pub fn withheld_in(&self, request: &HttpMessage) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if self.withheld.is_empty() {
            return out;
        }
        for p in request.variables() {
            if has(&self.withheld, p.name) && !out.iter().any(|o| o == p.name) {
                out.push(p.name.to_owned());
            }
        }
        out
    }

    /// Every `{{name}}` of `request` a send leaves as typed although the user
    /// defined it: withheld by the scope, or bound only in another origin's
    /// table (shown on the Recast request border). In first-use order, each
    /// once, with why (the scope's reason when any name is the scope's).
    pub fn left_in(&self, request: &HttpMessage) -> (Vec<String>, Option<WithheldWhy>) {
        let mut out: Vec<String> = Vec::new();
        if self.withheld.is_empty() && self.elsewhere.is_empty() {
            return (out, None);
        }
        let mut by_scope = false;
        for p in request.variables() {
            let scope = has(&self.withheld, p.name);
            if (scope || has(&self.elsewhere, p.name)) && !out.iter().any(|o| o == p.name) {
                by_scope |= scope;
                out.push(p.name.to_owned());
            }
        }
        let why = match (out.is_empty(), by_scope) {
            (true, _) => None,
            (false, true) => self.why.or(Some(WithheldWhy::HostOutOfScope)),
            (false, false) => Some(WithheldWhy::OtherOrigin),
        };
        (out, why)
    }

    /// True when `request` uses a name the project scope gates (a filled
    /// untargeted variable).
    pub fn uses_scoped(&self, request: &HttpMessage) -> bool {
        !self.scoped.is_empty()
            && request
                .variables()
                .iter()
                .any(|p| has(&self.scoped, p.name))
    }
}

/// The user's variables with the project scope that gates them (QA-2431):
/// what a sender is given to fill `{{name}}` with.
///
/// - an **untargeted** variable (a file's `[vars]`) fills a request only
///   when its connection target and request-line path are in the project
///   scope, read strictly (nothing is in scope without an include rule, as
///   the Apprentice's [`ScopeCage`](crate::apprentice::cage::ScopeCage)
///   reads it);
/// - a **target** variable (`[target."origin"]`) fills a request to that
///   origin, in scope or not (naming the origin is the permission).
///
/// The decision holds for the bytes that are sent (QA-2491):
/// [`fill`](Self::fill) checks the filled request again, and a sender that
/// changes it afterwards (a pre-send hook, a capture, a redirect's path)
/// asks [`may_carry`](Self::may_carry) about the final bytes and rebuilds
/// with [`fill_targeted`](Self::fill_targeted) when the answer is no.
///
/// The `Host` header is never read: only where the bytes go counts.
#[derive(Debug, Clone)]
pub struct UserVars {
    store: SharedVars,
    scope: crate::scope::SharedScope,
}

impl UserVars {
    /// The variables of `store`, gated by `scope`.
    pub fn new(store: SharedVars, scope: crate::scope::SharedScope) -> Self {
        Self { store, scope }
    }

    /// The scope that gates them (also an `in_scope` hook's, MR).
    pub fn scope(&self) -> &crate::scope::SharedScope {
        &self.scope
    }

    /// The variable store.
    pub fn store(&self) -> &SharedVars {
        &self.store
    }

    /// True when untargeted variables may fill `request` to `target`.
    pub fn untargeted_allowed(&self, target: &Target, request: &HttpMessage) -> bool {
        self.scope.get().request_in_scope(target, request)
    }

    /// Why untargeted variables may not fill `request` to `target` (asked
    /// only when they may not).
    pub fn why_not(&self, target: &Target) -> WithheldWhy {
        let scope = self.scope.get();
        if scope.is_empty() {
            WithheldWhy::NoScopeRule
        } else if scope.includes_target(target) {
            WithheldWhy::RequestOutOfScope
        } else {
            WithheldWhy::HostOutOfScope
        }
    }

    /// The user's names for `request` to `target` (no `target.*`), the
    /// scope read from `request` as it stands.
    pub fn resolve(&self, target: &Target, request: &HttpMessage) -> Resolved {
        let untargeted = self.untargeted_allowed(target, request);
        let mut resolved = self.store.get().resolve_scoped(target, untargeted);
        if !untargeted {
            resolved.why = Some(self.why_not(target));
        }
        resolved
    }

    /// The user's names for `target` with the untargeted tables left out
    /// whatever the request as written says, because the bytes sent are
    /// not in scope (QA-2491).
    pub fn resolve_targeted(&self, target: &Target) -> Resolved {
        let mut resolved = self.store.get().resolve_scoped(target, false);
        resolved.why = Some(self.why_not(target));
        resolved
    }

    /// True when the bytes `sent` to `target`, made from `written`, may
    /// carry the untargeted values `written` asks for: it asks for none, or
    /// `sent` is in scope (QA-2491). Asked about the final bytes, after
    /// everything that can change the request line (the fill itself, a
    /// capture, a pre-send hook, a redirect's new path).
    pub fn may_carry(&self, target: &Target, written: &HttpMessage, sent: &HttpMessage) -> bool {
        self.untargeted_allowed(target, sent)
            || !self
                .store
                .get()
                .resolve_scoped(target, true)
                .uses_scoped(written)
    }

    /// `request` with its `{{name}}`s filled for `target` (and `target.*`),
    /// see [`substitute`]; with the placeholders left as typed. The scope
    /// is read from `request` and again from the filled bytes (QA-2491: a
    /// value in the request line may move the path): when those left the
    /// scope, only the target tables fill.
    pub fn fill(
        &self,
        target: &Target,
        request: &HttpMessage,
        fix_length: bool,
    ) -> Result<Filled, HeadBreak> {
        let resolved = self.resolve(target, request);
        let scoped = resolved.uses_scoped(request);
        let filled = Self::fill_from(resolved, target, request, fix_length)?;
        if scoped && !self.untargeted_allowed(target, &filled.request) {
            return self.fill_targeted(target, request, fix_length);
        }
        Ok(filled)
    }

    /// [`fill`](Self::fill) from the target tables only: for a request
    /// whose final bytes left the scope after it was filled (QA-2491).
    pub fn fill_targeted(
        &self,
        target: &Target,
        request: &HttpMessage,
        fix_length: bool,
    ) -> Result<Filled, HeadBreak> {
        let resolved = self.resolve_targeted(target);
        Self::fill_from(resolved, target, request, fix_length)
    }

    fn fill_from(
        resolved: Resolved,
        target: &Target,
        request: &HttpMessage,
        fix_length: bool,
    ) -> Result<Filled, HeadBreak> {
        let (withheld, withheld_why) = resolved.left_in(request);
        let mut vars = resolved.vars;
        vars.seed_target(target);
        let s = substitute(request, &vars, fix_length)?;
        Ok(Filled {
            request: s.request,
            used: s.used,
            withheld,
            withheld_why,
        })
    }
}

/// A request filled by [`UserVars::fill`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filled {
    /// The request as it is sent.
    pub request: HttpMessage,
    /// The names substituted, in first-use order, each once.
    pub used: Vec<String>,
    /// The `{{name}}`s left as typed although the user defined them: the
    /// request is not in scope, or only another origin's table binds them.
    pub withheld: Vec<String>,
    /// Why they were left.
    pub withheld_why: Option<WithheldWhy>,
}

/// A request with its variables substituted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substituted {
    /// The request as it is sent.
    pub request: HttpMessage,
    /// The names substituted, in first-use order, each once.
    pub used: Vec<String>,
}

/// A variable's value holds a line break and its placeholder sits in the
/// request line or a header: substituting it would split the head into new
/// lines, so the send is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the value of `{{{{{0}}}}}` has a line break and cannot go in a request line or header")]
pub struct HeadBreak(pub String);

/// The end of the request head (past the blank line), or the whole length.
pub(crate) fn head_end(request: &[u8]) -> usize {
    request
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(request.len(), |p| p + 4)
}

/// Substitutes every bound `{{name}}` the user wrote in `request` from
/// `vars` (one that came with a recorded request is text). Unknown
/// names stay verbatim (a literal `{{7*7}}` payload is untouched). With
/// nothing to substitute the request is returned as it is (same buffer).
/// `fix_length` rewrites `Content-Length` to the body's new length when a
/// substitution changed the request.
pub fn substitute(
    request: &HttpMessage,
    vars: &Vars,
    fix_length: bool,
) -> Result<Substituted, HeadBreak> {
    let mut used: Vec<String> = Vec::new();
    for p in request.variables() {
        if vars.contains(p.name) && !used.iter().any(|u| u == p.name) {
            used.push(p.name.to_owned());
        }
    }
    if used.is_empty() {
        return Ok(Substituted {
            request: request.clone(),
            used,
        });
    }
    let mut request = vars
        .fill_request(request, head_end(request.as_bytes()))
        .map_err(HeadBreak)?;
    if fix_length {
        // A request whose length cannot be rewritten (no parsable head) is
        // sent as substituted.
        if let Ok(fixed) = request.with_updated_content_length() {
            request = fixed;
        }
    }
    Ok(Substituted { request, used })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::net::Scheme;

    /// A request the user wrote.
    fn mine(raw: impl Into<bytes::Bytes>) -> HttpMessage {
        HttpMessage::request(raw).typed()
    }

    /// UX-01-04: names nothing defines, in first-use order, each once;
    /// names already left for a reason are not repeated.
    #[test]
    fn undefined_names_are_listed_once_in_order() {
        let left = vec!["tok".to_owned()];
        assert_eq!(
            undefined_in(b"{{b}} {{tok}} {{a}} {{b}}", &left),
            ["b", "a"]
        );
        assert!(undefined_in(b"no placeholders {{", &left).is_empty());
        // A template probe is payload text, not a missing variable.
        assert!(undefined_in(b"{{7*7}} {{ 1 }}", &left).is_empty());
    }

    fn api() -> Target {
        Target::new(Scheme::Https, "api.example.com", 443)
    }

    fn file(text: &str) -> VarFile {
        VarFile::from_toml(text).expect("parses")
    }

    fn store() -> VarStore {
        VarStore {
            global: file(
                "[vars]\nbase = \"https://global.example\"\nua = \"hexe\"\n\
                 [target.\"https://api.example.com\"]\ntoken = \"global-target\"\n",
            ),
            project: file(
                "[vars]\nbase = \"https://staging.example.com\"\ntoken = \"project\"\n\
                 [target.\"https://api.example.com\"]\nrole = \"admin\"\n",
            ),
        }
    }

    fn value(vars: &Vars, name: &str) -> String {
        String::from_utf8_lossy(vars.get(name).expect("bound")).into_owned()
    }

    #[test]
    fn the_narrowest_scope_wins() {
        let vars = store().resolve(&api());
        // project over global
        assert_eq!(value(&vars, "base"), "https://staging.example.com");
        // a target scope over the project scope, even from the global file
        assert_eq!(value(&vars, "token"), "global-target");
        assert_eq!(value(&vars, "role"), "admin");
        assert_eq!(value(&vars, "ua"), "hexe");
        // the engine's own names are always there
        assert_eq!(value(&vars, "target.host"), "api.example.com");
    }

    #[test]
    fn another_target_does_not_see_target_variables() {
        let other = Target::new(Scheme::Https, "www.example.com", 443);
        let vars = store().resolve(&other);
        assert_eq!(value(&vars, "token"), "project");
        assert!(!vars.contains("role"));
    }

    #[test]
    fn entries_mark_shadowed_values() {
        let entries = store().entries(Some(&api()));
        let of = |name: &str, scope: VarScope| {
            entries
                .iter()
                .find(|e| e.name == name && e.scope == scope)
                .expect("listed")
        };
        assert!(of("base", VarScope::Global).shadowed);
        assert!(!of("base", VarScope::Project).shadowed);
        assert!(of("token", VarScope::Project).shadowed);
        assert!(!of("token", VarScope::GlobalTarget).shadowed);
        // Without a target only the file scopes are listed.
        let entries = store().entries(None);
        assert!(entries
            .iter()
            .all(|e| matches!(e.scope, VarScope::Global | VarScope::Project)));
    }

    #[test]
    fn target_keys_are_normalised() {
        let f = file("[target.\"HTTPS://API.example.com:443/\"]\nt = \"1\"\n");
        assert!(f.target.contains_key("https://api.example.com"));
        let f = file("[target.\"http://10.0.0.1:8080\"]\nt = \"1\"\n");
        assert!(f.target.contains_key("http://10.0.0.1:8080"));
        for bad in ["api.example.com", "ftp://x", "https://a/b", "https://"] {
            let text = format!("[target.\"{bad}\"]\nt = \"1\"\n");
            assert!(
                matches!(VarFile::from_toml(&text), Err(VarError::BadTarget(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn bad_files_are_refused_with_the_reason() {
        assert!(matches!(
            VarFile::from_toml("[vars]\n\"a b\" = \"1\"\n"),
            Err(VarError::BadName(_))
        ));
        assert!(matches!(
            VarFile::from_toml("[vars]\n\"target.host\" = \"evil\"\n"),
            Err(VarError::Reserved(_))
        ));
        // The scanner's Oracle payload names (M8) are HEXE's too.
        assert!(matches!(
            VarFile::from_toml("[vars]\n\"oast.host\" = \"evil.example\"\n"),
            Err(VarError::Reserved(_))
        ));
        assert!(matches!(check_name("oast.url"), Err(VarError::Reserved(_))));
        assert!(matches!(
            VarFile::from_toml("[vars]\nx = 1\n"),
            Err(VarError::Parse(_))
        ));
        assert!(matches!(
            VarFile::from_toml("[other]\nx = \"1\"\n"),
            Err(VarError::Parse(_))
        ));
        let big = format!("[vars]\nx = \"{}\"\n", "a".repeat(MAX_VALUE + 1));
        assert!(matches!(
            VarFile::from_toml(&big),
            Err(VarError::ValueTooLarge(_))
        ));
        let huge = "#".repeat(MAX_FILE + 1);
        assert_eq!(VarFile::from_toml(&huge), Err(VarError::TooLarge));
    }

    #[test]
    fn a_file_round_trips_and_edits() {
        let mut f = VarFile::default();
        f.set(None, "base", "https://a.example").expect("set");
        f.set(Some(&api()), "token", "abc\"def").expect("set");
        let again = file(&f.to_toml());
        assert_eq!(again, f);
        assert!(f.remove(Some(&api()), "token"));
        assert!(f.target.is_empty(), "an emptied target table goes");
        assert!(!f.remove(None, "nope"));
        assert!(f.set(None, "bad name", "x").is_err());
        assert!(f.set(None, "payload.raw", "x").is_err());
    }

    #[test]
    fn a_request_is_substituted_and_reports_what_it_used() {
        let vars = store().resolve(&api());
        let req = mine(
            b"GET /me?r={{role}} HTTP/1.1\r\nHost: {{target.host}}\r\n\
              Authorization: Bearer {{ token }}\r\nX-T: {{7*7}} {{unknown}}\r\n\r\n"
                .to_vec(),
        );
        let got = substitute(&req, &vars, false).expect("substitutes");
        assert_eq!(
            got.request.as_bytes(),
            b"GET /me?r=admin HTTP/1.1\r\nHost: api.example.com\r\n\
              Authorization: Bearer global-target\r\nX-T: {{7*7}} {{unknown}}\r\n\r\n"
        );
        assert_eq!(got.used, ["role", "target.host", "token"]);
    }

    #[test]
    fn a_request_without_variables_is_returned_as_it_is() {
        let vars = store().resolve(&api());
        let req = mine(b"GET /{{7*7}} HTTP/1.1\r\nHost: a\r\n\r\n".to_vec());
        let got = substitute(&req, &vars, true).expect("substitutes");
        assert_eq!(got.request.as_bytes(), req.as_bytes());
        assert!(got.used.is_empty());
    }

    #[test]
    fn a_body_substitution_can_fix_the_length() {
        let mut vars = Vars::new();
        vars.set("v", b"longer-value".to_vec());
        let req = mine(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 7\r\n\r\nx={{v}}".to_vec());
        let fixed = substitute(&req, &vars, true).expect("substitutes");
        assert!(fixed
            .request
            .as_bytes()
            .windows(18)
            .any(|w| w == b"Content-Length: 14"));
        let kept = substitute(&req, &vars, false).expect("substitutes");
        assert!(kept
            .request
            .as_bytes()
            .windows(17)
            .any(|w| w == b"Content-Length: 7"));
    }

    #[test]
    fn a_line_break_in_a_head_value_is_refused() {
        let mut vars = Vars::new();
        vars.set("evil", b"x\r\nX-Injected: 1".to_vec());
        let head = mine(b"GET / HTTP/1.1\r\nA: {{evil}}\r\n\r\n".to_vec());
        assert_eq!(
            substitute(&head, &vars, false),
            Err(HeadBreak("evil".to_owned()))
        );
        // In a body it is the user's bytes.
        let body = mine(b"POST / HTTP/1.1\r\nA: b\r\n\r\n{{evil}}".to_vec());
        assert!(substitute(&body, &vars, false).is_ok());
    }

    fn user_vars(scope: crate::scope::Scope) -> UserVars {
        UserVars::new(
            SharedVars::new(store()),
            crate::scope::SharedScope::new(scope),
        )
    }

    fn get(path: &str) -> HttpMessage {
        mine(format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\n\r\n"))
    }

    const USES: &[u8] = b"GET /?b={{base}}&t={{token}}&r={{role}}&u={{ua}} HTTP/1.1\r\n\
                          Host: x\r\n\r\n";

    /// QA-2431 rule 1 and the unchanged precedence: in scope every scope
    /// fills, narrowest winning, exactly as before.
    #[test]
    fn in_scope_every_scope_fills_with_the_old_precedence() {
        use crate::scope::{Scope, ScopeRule};
        let uv = user_vars(Scope::new().include(ScopeRule::host("api.example.com").unwrap()));
        let resolved = uv.resolve(&api(), &get("/"));
        assert!(resolved.withheld.is_empty());
        let mut old = store().resolve(&api());
        let mut new = resolved.vars;
        new.seed_target(&api());
        for name in ["base", "token", "role", "ua", "target.host"] {
            assert_eq!(new.get(name), old.get(name), "{name}");
        }
        old.set("x", b"y".to_vec());
        assert!(!new.contains("x"));
    }

    /// Rule 1: out of scope the untargeted variables stay as typed (and are
    /// reported); the target's own tables still fill. The `Host` header is
    /// never read.
    #[test]
    fn out_of_scope_only_the_targets_own_tables_fill() {
        use crate::scope::{Scope, ScopeRule};
        // `evil.example` (the Host header below) is in scope, the
        // connection target is not.
        let uv = user_vars(Scope::new().include(ScopeRule::host("evil.example").unwrap()));
        let filled = uv.fill(&api(), &mine(USES.to_vec()), false).expect("fills");
        assert_eq!(
            filled.request.as_bytes(),
            b"GET /?b={{base}}&t=global-target&r=admin&u={{ua}} HTTP/1.1\r\nHost: x\r\n\r\n"
        );
        assert_eq!(filled.withheld, ["base", "ua"]);
    }

    /// Rule 1, strict: with no include rule nothing is in scope; a path
    /// outside a path-limited rule is out of scope too.
    #[test]
    fn the_scope_is_read_strictly() {
        use crate::scope::{Scope, ScopeRule};
        let uv = user_vars(Scope::new());
        assert!(!uv.untargeted_allowed(&api(), &get("/")));
        let other = Target::new(Scheme::Https, "www.example.com", 443);
        let resolved = uv.resolve(&other, &get("/"));
        assert!(resolved.vars.get("base").is_none() && resolved.vars.get("token").is_none());
        assert_eq!(resolved.withheld, ["base", "token", "ua"]);
        let uv = user_vars(
            Scope::new().include(
                ScopeRule::host("api.example.com")
                    .unwrap()
                    .with_path("/app")
                    .unwrap(),
            ),
        );
        assert!(uv.untargeted_allowed(&api(), &get("/app/x")));
        assert!(!uv.untargeted_allowed(&api(), &get("/admin")));
    }

    /// QA-2431 review: the path a server might read must be inside a
    /// path-limited rule: `..`, encoded dots, absolute-form request lines
    /// and an in-scope `Host` with an out-of-scope connection target do not
    /// open the untargeted variables.
    #[test]
    fn path_tricks_do_not_open_a_path_limited_scope() {
        use crate::scope::{Scope, ScopeRule};
        let uv = user_vars(
            Scope::new().include(
                ScopeRule::host("api.example.com")
                    .unwrap()
                    .with_path("/app")
                    .unwrap(),
            ),
        );
        for path in [
            "/app/../admin",
            "/app/%2e%2e/admin",
            "/app/%2E%2E/admin",
            "/app/..%2fadmin",
            "/app/.%2e/admin",
            "/admin/../app/../admin",
            "//evil.example/admin",
            "*",
            "",
        ] {
            assert!(!uv.untargeted_allowed(&api(), &get(path)), "{path:?}");
        }
        let elsewhere = Target::new(Scheme::Https, "evil.example", 443);
        let absolute = get("https://api.example.com/app/x");
        assert!(!uv.untargeted_allowed(&elsewhere, &absolute));
        assert!(uv.untargeted_allowed(&api(), &get("/app/./x")));
        // An absolute-form line is read by its path, as the scope matcher
        // and the cage read it; its authority never chooses the
        // connection (QA-2492 notes the in-scope-open-proxy edge).
        assert!(uv.untargeted_allowed(&api(), &get("https://evil.example/app")));
    }

    /// Rule 2: a target table fills only its own origin, in scope or not.
    #[test]
    fn a_target_table_never_fills_another_origin() {
        let uv = user_vars(crate::scope::Scope::new());
        let other = Target::new(Scheme::Https, "api.example.com", 8443);
        let resolved = uv.resolve(&other, &get("/"));
        assert!(resolved.vars.get("role").is_none(), "another port");
        assert!(resolved.vars.get("token").is_none());
        let own = uv.resolve(&api(), &get("/"));
        assert_eq!(value(&own.vars, "role"), "admin");
        assert_eq!(value(&own.vars, "token"), "global-target");
        // A name in a target table is never reported withheld.
        assert_eq!(own.withheld, ["base", "ua"]);
        assert!(own.withheld_in(&mine("{{token}} {{ua}} {{ua}} {{nope}}")) == ["ua"]);
    }

    #[test]
    fn a_shared_store_swaps_as_a_whole() {
        let shared = SharedVars::default();
        assert!(shared.get().is_empty());
        shared.set(store());
        assert!(!shared.get().is_empty());
    }

    fn app_only() -> crate::scope::Scope {
        use crate::scope::{Scope, ScopeRule};
        Scope::new().include(
            ScopeRule::host("api.example.com")
                .unwrap()
                .with_path("/app")
                .unwrap(),
        )
    }

    /// QA-2491: the scope decision holds for the filled bytes. A value in
    /// the request line that moves the path out of a path-limited rule
    /// means no untargeted value is filled at all (the target tables still
    /// are), and the names are reported with the reason.
    #[test]
    fn a_filled_path_that_leaves_the_scope_takes_the_untargeted_values_back() {
        let mut s = store();
        s.project.vars.insert("p".into(), "../admin".into());
        let uv = UserVars::new(
            SharedVars::new(s),
            crate::scope::SharedScope::new(app_only()),
        );
        let req = mine(
            b"GET /app/{{p}} HTTP/1.1\r\nHost: x\r\nX-Ua: {{ua}}\r\nX-Role: {{role}}\r\n\r\n"
                .to_vec(),
        );
        assert!(uv.untargeted_allowed(&api(), &req), "as written: in scope");
        let filled = uv.fill(&api(), &req, false).expect("fills");
        assert_eq!(
            filled.request.as_bytes(),
            b"GET /app/{{p}} HTTP/1.1\r\nHost: x\r\nX-Ua: {{ua}}\r\nX-Role: admin\r\n\r\n"
        );
        assert_eq!(filled.withheld, ["p", "ua"]);
        assert_eq!(filled.withheld_why, Some(WithheldWhy::RequestOutOfScope));
        assert_eq!(filled.used, ["role"]);
        // A value that stays inside the rule fills as before.
        let mut s = store();
        s.project.vars.insert("p".into(), "users".into());
        let uv = UserVars::new(
            SharedVars::new(s),
            crate::scope::SharedScope::new(app_only()),
        );
        let filled = uv.fill(&api(), &req, false).expect("fills");
        assert!(filled.request.as_bytes().starts_with(b"GET /app/users "));
        assert!(filled.withheld.is_empty() && filled.withheld_why.is_none());
    }

    /// QA-2491: a sender asks about the final bytes. Untargeted values may
    /// ride only while those are in scope; a request that asks for none
    /// may always go.
    #[test]
    fn may_carry_reads_the_bytes_sent() {
        let uv = user_vars(app_only());
        let written = mine(b"GET /app/x HTTP/1.1\r\nX: {{ua}}\r\n\r\n".to_vec());
        assert!(uv.may_carry(&api(), &written, &get("/app/x")));
        assert!(!uv.may_carry(&api(), &written, &get("/admin/x")));
        // Only a target-table name: nothing the scope gates.
        let targeted = mine(b"GET /app/x HTTP/1.1\r\nX: {{role}}\r\n\r\n".to_vec());
        assert!(uv.may_carry(&api(), &targeted, &get("/admin/x")));
        // `token` is the target table's here (it shadows `[vars]`).
        let shadowed = mine(b"GET /app/x HTTP/1.1\r\nX: {{token}}\r\n\r\n".to_vec());
        assert!(uv.may_carry(&api(), &shadowed, &get("/admin/x")));
    }

    /// The reason is the scope's state at the cast: no include rule at all,
    /// a host no rule names, or a request outside a rule that names it.
    #[test]
    fn the_reason_tells_no_rule_from_host_from_request() {
        use crate::scope::{Scope, ScopeRule};
        let uses = mine(b"GET /x HTTP/1.1\r\nX: {{ua}}\r\n\r\n".to_vec());
        let why = |scope: Scope| {
            user_vars(scope)
                .fill(&api(), &uses, false)
                .expect("fills")
                .withheld_why
        };
        assert_eq!(why(Scope::new()), Some(WithheldWhy::NoScopeRule));
        assert_eq!(
            why(Scope::new().include(ScopeRule::host("other.example").unwrap())),
            Some(WithheldWhy::HostOutOfScope)
        );
        assert_eq!(why(app_only()), Some(WithheldWhy::RequestOutOfScope));
        assert_eq!(
            why(Scope::new().include(ScopeRule::host("api.example.com").unwrap())),
            None
        );
    }

    /// QA-2492: a name bound only in another origin's target table is left
    /// as typed and reported, in scope or not; target keys are exact, so a
    /// trailing-dot or IP-literal spelling of the server is another origin.
    #[test]
    fn a_name_of_another_origins_table_is_reported() {
        use crate::scope::{Scope, ScopeRule};
        let all = Scope::new().include(ScopeRule::host("*").unwrap());
        let uv = user_vars(all);
        let req = mine(
            b"GET / HTTP/1.1\r\nX-Role: {{role}}\r\nX-Role2: {{role}}\r\nX: {{nope}}\r\n\r\n"
                .to_vec(),
        );
        for host in [
            "api.example.com.",
            "93.184.216.34",
            "[::1]",
            "www.example.com",
        ] {
            let t = Target::new(Scheme::Https, host, 443);
            let filled = uv.fill(&t, &req, false).expect("fills");
            assert_eq!(filled.request.as_bytes(), req.as_bytes(), "{host}");
            assert_eq!(filled.withheld, ["role"], "{host}");
            assert_eq!(
                filled.withheld_why,
                Some(WithheldWhy::OtherOrigin),
                "{host}"
            );
        }
        // Its own origin: filled, nothing to report.
        let filled = uv.fill(&api(), &req, false).expect("fills");
        assert!(filled.withheld.is_empty() && filled.withheld_why.is_none());
        // With a scope-withheld name beside it, the scope's reason is said.
        let uv = user_vars(Scope::new());
        let both = mine(b"GET /?{{role}}&{{ua}} HTTP/1.1\r\n\r\n".to_vec());
        let t = Target::new(Scheme::Https, "www.example.com", 443);
        let filled = uv.fill(&t, &both, false).expect("fills");
        assert_eq!(filled.withheld, ["role", "ua"]);
        assert_eq!(filled.withheld_why, Some(WithheldWhy::NoScopeRule));
    }

    /// CRASHFILES-7: every value `set` accepts can be read back. Five
    /// values under the value limit made a file over the file limit, and
    /// then none of the variables loaded.
    #[test]
    fn a_file_set_accepts_is_never_too_large_to_load() {
        let mut f = VarFile::default();
        let value = "v".repeat(MAX_VALUE);
        for i in 0..5 {
            let before = f.clone();
            if f.set(None, &format!("v{i}"), &value).is_err() {
                assert_eq!(f, before, "a refused value changes nothing");
                break;
            }
        }
        let back = VarFile::from_toml(&f.to_toml());
        assert!(back.as_ref() == Ok(&f), "not read back: {:?}", back.err());
    }

    proptest::proptest! {
        /// Any text is variables or an error; what parses round-trips.
        #[test]
        fn any_variables_file_is_read_without_a_panic(
            junk in "\\PC{0,200}",
            key in "(https?://)?[a-zA-Z0-9.:/@\\[\\] -]{0,30}",
            name in "[a-z._-]{0,8}",
            value in "[ -~&&[^\"\\\\]]{0,30}",
        ) {
            let _ = VarFile::from_toml(&junk);
            let text = format!("[target.\"{key}\"]\n\"{name}\" = \"{value}\"\n");
            if let Ok(f) = VarFile::from_toml(&text) {
                proptest::prop_assert_eq!(VarFile::from_toml(&f.to_toml()), Ok(f));
            }
        }
    }
}
