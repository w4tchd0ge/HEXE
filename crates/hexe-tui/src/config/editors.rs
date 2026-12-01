//! `[editors]`: which editor opens a message (build prompt §8).
//!
//! ```toml
//! [editors]
//! default  = "builtin"      # builtin | $EDITOR | template name | command
//! recast   = "nvim"
//! nvim     = "nvim {file}"  # any other key is a named command template
//! ```
//!
//! `repeater` and `intruder` (the keys before the Repeater → Recast and
//! Intruder → Ritual renames) are read as `recast` and `ritual` with a
//! deprecation warning ([`LEGACY_KEYS`]).
//!
//! This module only stores and resolves the configuration; launching (temp
//! file, suspending the TUI, re-ingesting) is [`crate::external_editor`] (C4).
//! Resolution:
//!
//! 1. the context's entry (`recast`, `ritual`, `body`) if set, else
//!    `default`;
//! 2. that spec is `builtin`, `$EDITOR` (the environment variable, or the
//!    built-in editor when it is unset), the name of a template, or a
//!    literal command.
//!
//! If the chosen external editor cannot be started, the launcher walks
//! [`EditorsConfig::fallback_chain`]: the choice, then `$EDITOR`, then the
//! built-in editor.

// Some accessors are only used by tests and the launcher.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

use serde::Deserialize;

/// Placeholder replaced by the temp file path.
pub const FILE_PLACEHOLDER: &str = "{file}";

/// Spec value meaning the built-in editor.
const BUILTIN: &str = "builtin";
/// Spec value meaning the `EDITOR` environment variable.
const ENV_EDITOR: &str = "$EDITOR";

/// Where an editor is being opened from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditorContext {
    /// Recast request editor (`recast`).
    Recast,
    /// Ritual base request (`ritual`).
    Ritual,
    /// A message body opened on its own (`body`).
    Body,
    /// Anywhere else: only `default` applies.
    Other,
}

impl EditorContext {
    /// The `[editors]` key for this context, if it has one.
    pub fn key(self) -> Option<&'static str> {
        match self {
            EditorContext::Recast => Some("recast"),
            EditorContext::Ritual => Some("ritual"),
            EditorContext::Body => Some("body"),
            EditorContext::Other => None,
        }
    }
}

/// Where a resolved external command came from (for messages like
/// "recast editor `nvim` not found, trying $EDITOR").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorOrigin {
    /// An `[editors]` entry: `default`, `recast`, … (the key).
    Config(&'static str),
    /// The `EDITOR` environment variable.
    EnvEditor,
}

/// The editor to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorChoice {
    /// hexe's own request-aware editor.
    Builtin,
    /// An external command.
    External {
        /// Command line containing [`FILE_PLACEHOLDER`] at least once
        /// (appended if the configured string had none). Turn it into an
        /// argv with [`command_argv`]; never hand it to a shell.
        template: String,
        /// Which setting produced it.
        origin: EditorOrigin,
    },
}

/// `[editors]`: raw strings as written, interpreted by [`Self::resolve`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "BTreeMap<String, String>")]
pub struct EditorsConfig {
    /// `default` (falls back to `builtin`).
    pub default: String,
    /// `recast`, if set.
    pub recast: Option<String>,
    /// `ritual`, if set.
    pub ritual: Option<String>,
    /// `body`, if set.
    pub body: Option<String>,
    /// Every other key: named command templates.
    pub templates: BTreeMap<String, String>,
    /// Deprecation warnings for renamed keys read as aliases
    /// ([`LEGACY_KEYS`]).
    pub legacy: Vec<String>,
}

/// Renamed `[editors]` keys, still read: old key → current key. The new
/// key wins when both are set.
pub const LEGACY_KEYS: &[(&str, &str)] = &[("repeater", "recast"), ("intruder", "ritual")];

impl Default for EditorsConfig {
    fn default() -> Self {
        Self {
            default: BUILTIN.to_owned(),
            recast: None,
            ritual: None,
            body: None,
            templates: BTreeMap::new(),
            legacy: Vec::new(),
        }
    }
}

impl From<BTreeMap<String, String>> for EditorsConfig {
    fn from(mut map: BTreeMap<String, String>) -> Self {
        let mut legacy = Vec::new();
        for (old, new) in LEGACY_KEYS {
            let Some(value) = map.remove(*old) else {
                continue;
            };
            if map.contains_key(*new) {
                legacy.push(format!(
                    "[editors] `{old}` is ignored: it was renamed `{new}`, which is also set"
                ));
            } else {
                legacy.push(format!(
                    "[editors] `{old}` was renamed `{new}`; read as `{new}` (rename the key)"
                ));
                map.insert((*new).to_owned(), value);
            }
        }
        Self {
            default: map.remove("default").unwrap_or_else(|| BUILTIN.to_owned()),
            recast: map.remove("recast"),
            ritual: map.remove("ritual"),
            body: map.remove("body"),
            templates: map,
            legacy,
        }
    }
}

impl EditorsConfig {
    /// The raw spec for `ctx`: its own entry if set, else `default`.
    fn spec(&self, ctx: EditorContext) -> (&'static str, &str) {
        let own = match ctx {
            EditorContext::Recast => self.recast.as_deref(),
            EditorContext::Ritual => self.ritual.as_deref(),
            EditorContext::Body => self.body.as_deref(),
            EditorContext::Other => None,
        };
        match (ctx.key(), own) {
            (Some(key), Some(spec)) if !spec.trim().is_empty() => (key, spec),
            _ => ("default", self.default.as_str()),
        }
    }

    /// The editor to open for `ctx`. `env_editor` is the value of `EDITOR`
    /// (passed in so callers and tests control the environment).
    pub fn resolve(&self, ctx: EditorContext, env_editor: Option<&str>) -> EditorChoice {
        let (key, spec) = self.spec(ctx);
        self.interpret(key, spec, env_editor)
    }

    /// Editors to try in order when launching fails: the resolved choice,
    /// then `$EDITOR`, then the built-in editor (duplicates removed; always
    /// ends with, and stops at, [`EditorChoice::Builtin`]).
    pub fn fallback_chain(
        &self,
        ctx: EditorContext,
        env_editor: Option<&str>,
    ) -> Vec<EditorChoice> {
        let first = self.resolve(ctx, env_editor);
        if first == EditorChoice::Builtin {
            // The built-in editor cannot fail to start.
            return vec![first];
        }
        let mut chain = vec![first];
        if let Some(env) = env_choice(env_editor) {
            let dup = chain.iter().any(|c| same_command(c, &env));
            if !dup {
                chain.push(env);
            }
        }
        chain.push(EditorChoice::Builtin);
        chain
    }

    fn interpret(&self, key: &'static str, spec: &str, env_editor: Option<&str>) -> EditorChoice {
        let spec = spec.trim();
        if spec.is_empty() || spec.eq_ignore_ascii_case(BUILTIN) {
            return EditorChoice::Builtin;
        }
        if spec == ENV_EDITOR {
            return env_choice(env_editor).unwrap_or(EditorChoice::Builtin);
        }
        let command = match self.templates.get(spec) {
            Some(t) if !t.trim().is_empty() => t.trim(),
            _ => spec,
        };
        EditorChoice::External {
            template: with_file(command),
            origin: EditorOrigin::Config(key),
        }
    }

    /// Problems worth a warning: empty entries and templates.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = self.legacy.clone();
        let entries = [
            ("default", Some(&self.default)),
            ("recast", self.recast.as_ref()),
            ("ritual", self.ritual.as_ref()),
            ("body", self.body.as_ref()),
        ];
        for (key, v) in entries {
            if v.is_some_and(|v| v.trim().is_empty()) {
                out.push(format!(
                    "[editors] `{key}` is empty; using the built-in editor"
                ));
            }
        }
        for (name, t) in &self.templates {
            if t.trim().is_empty() {
                out.push(format!(
                    "[editors] template `{name}` is empty; `{name}` is run as a command"
                ));
            }
        }
        let commands = entries
            .iter()
            .filter_map(|(key, v)| v.map(|v| (*key, v.as_str())))
            .filter(|(_, v)| {
                let v = v.trim();
                !v.is_empty()
                    && !v.eq_ignore_ascii_case(BUILTIN)
                    && v != ENV_EDITOR
                    && !self.templates.contains_key(v)
            })
            .chain(self.templates.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .filter(|(_, v)| !v.trim().is_empty());
        for (key, command) in commands {
            if let Err(e) = command_argv(&with_file(command.trim()), Path::new("f")) {
                out.push(format!("[editors] `{key}`: {e}"));
            }
        }
        out
    }
}

fn env_choice(env_editor: Option<&str>) -> Option<EditorChoice> {
    let env = env_editor.map(str::trim).filter(|s| !s.is_empty())?;
    Some(EditorChoice::External {
        template: with_file(env),
        origin: EditorOrigin::EnvEditor,
    })
}

fn same_command(a: &EditorChoice, b: &EditorChoice) -> bool {
    match (a, b) {
        (
            EditorChoice::External { template: x, .. },
            EditorChoice::External { template: y, .. },
        ) => x == y,
        _ => a == b,
    }
}

/// Why an editor command line cannot be turned into an argv.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditorCommandError {
    /// Unbalanced quotes or a trailing backslash.
    #[error("cannot split `{0}` into arguments (unbalanced quote or trailing backslash)")]
    Unparsable(String),
    /// Nothing left after splitting.
    #[error("the command is empty")]
    Empty,
    /// `{file}` in the program position would execute the message.
    #[error("`{{file}}` cannot be the program name in `{0}`")]
    FileAsProgram(String),
}

/// Builds the argv for an external editor from a resolved `template`.
///
/// The template is split with POSIX shell-word rules (quotes, backslash
/// escapes; no expansion, no pipes or redirection) **before** `{file}` is
/// substituted, and `file` is spliced into the words that contain the
/// placeholder. The path therefore always stays inside its argument: spaces,
/// quotes or `;` in it cannot create or break words. The result is meant for
/// `Command::new(argv[0]).args(&argv[1..])`, never for `sh -c`.
pub fn command_argv(template: &str, file: &Path) -> Result<Vec<OsString>, EditorCommandError> {
    let words = shlex::split(template)
        .ok_or_else(|| EditorCommandError::Unparsable(template.to_owned()))?;
    let Some(program) = words.first() else {
        return Err(EditorCommandError::Empty);
    };
    if program.contains(FILE_PLACEHOLDER) {
        return Err(EditorCommandError::FileAsProgram(template.to_owned()));
    }
    Ok(words
        .iter()
        .map(|word| {
            let mut arg = OsString::new();
            for (i, part) in word.split(FILE_PLACEHOLDER).enumerate() {
                if i > 0 {
                    arg.push(file.as_os_str());
                }
                arg.push(part);
            }
            arg
        })
        .collect())
}

/// `command` with `{file}` appended unless it already has one.
fn with_file(command: &str) -> String {
    if command.contains(FILE_PLACEHOLDER) {
        command.to_owned()
    } else {
        format!("{command} {FILE_PLACEHOLDER}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(toml_text: &str) -> EditorsConfig {
        toml::from_str(toml_text).unwrap()
    }

    fn ext(template: &str, origin: EditorOrigin) -> EditorChoice {
        EditorChoice::External {
            template: template.to_owned(),
            origin,
        }
    }

    /// `repeater` (before the Repeater → Recast rename) is read as `recast`
    /// with a warning; when both are set `recast` wins.
    #[test]
    fn the_old_repeater_key_is_an_alias_for_recast() {
        let c = cfg(r#"repeater = "nvim""#);
        assert_eq!(c.recast.as_deref(), Some("nvim"));
        assert!(!c.templates.contains_key("repeater"));
        assert_eq!(
            c.resolve(EditorContext::Recast, None),
            ext("nvim {file}", EditorOrigin::Config("recast"))
        );
        let w = c.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("`repeater` was renamed `recast`"), "{w:?}");

        let both = cfg("repeater = \"vi\"\nrecast = \"nvim\"\n");
        assert_eq!(both.recast.as_deref(), Some("nvim"));
        assert!(!both.templates.contains_key("repeater"));
        let w = both.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("`repeater` is ignored"), "{w:?}");

        assert!(cfg(r#"recast = "nvim""#).warnings().is_empty());
    }

    /// `intruder` (before the Intruder → Ritual rename) is read as `ritual`
    /// with a warning; when both are set `ritual` wins.
    #[test]
    fn the_old_intruder_key_is_an_alias_for_ritual() {
        let c = cfg(r#"intruder = "nvim""#);
        assert_eq!(c.ritual.as_deref(), Some("nvim"));
        assert!(!c.templates.contains_key("intruder"));
        assert_eq!(
            c.resolve(EditorContext::Ritual, None),
            ext("nvim {file}", EditorOrigin::Config("ritual"))
        );
        let w = c.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("`intruder` was renamed `ritual`"), "{w:?}");

        let both = cfg("intruder = \"vi\"\nritual = \"nvim\"\n");
        assert_eq!(both.ritual.as_deref(), Some("nvim"));
        assert!(!both.templates.contains_key("intruder"));
        let w = both.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("`intruder` is ignored"), "{w:?}");

        assert!(cfg(r#"ritual = "nvim""#).warnings().is_empty());
    }

    #[test]
    fn defaults_are_builtin_even_with_editor_set() {
        let c = EditorsConfig::default();
        for ctx in [
            EditorContext::Recast,
            EditorContext::Ritual,
            EditorContext::Body,
            EditorContext::Other,
        ] {
            assert_eq!(c.resolve(ctx, Some("vim")), EditorChoice::Builtin);
            assert_eq!(c.resolve(ctx, None), EditorChoice::Builtin);
        }
    }

    #[test]
    fn context_entry_beats_default() {
        let c = cfg(r#"
            default = "nano"
            recast = "nvim"
            nvim = "nvim -n {file}"
            "#);
        assert_eq!(
            c.resolve(EditorContext::Recast, Some("vi")),
            ext("nvim -n {file}", EditorOrigin::Config("recast"))
        );
        // Ritual has no entry: `default`, a literal command.
        assert_eq!(
            c.resolve(EditorContext::Ritual, Some("vi")),
            ext("nano {file}", EditorOrigin::Config("default"))
        );
        assert_eq!(c.templates.len(), 1);
    }

    #[test]
    fn env_editor_spec() {
        let c = cfg(r#"default = "$EDITOR""#);
        assert_eq!(
            c.resolve(EditorContext::Body, Some("code --wait")),
            ext("code --wait {file}", EditorOrigin::EnvEditor)
        );
        assert_eq!(c.resolve(EditorContext::Body, None), EditorChoice::Builtin);
        assert_eq!(
            c.resolve(EditorContext::Body, Some("  ")),
            EditorChoice::Builtin
        );
    }

    #[test]
    fn file_placeholder_kept_or_appended() {
        let c = cfg(r#"
            body = "hx"
            ritual = "ed {file} --flag"
            "#);
        assert_eq!(
            c.resolve(EditorContext::Body, None),
            ext("hx {file}", EditorOrigin::Config("body"))
        );
        assert_eq!(
            c.resolve(EditorContext::Ritual, None),
            ext("ed {file} --flag", EditorOrigin::Config("ritual"))
        );
    }

    #[test]
    fn fallback_chain_order() {
        let c = cfg(r#"recast = "nvim""#);
        assert_eq!(
            c.fallback_chain(EditorContext::Recast, Some("vim")),
            vec![
                ext("nvim {file}", EditorOrigin::Config("recast")),
                ext("vim {file}", EditorOrigin::EnvEditor),
                EditorChoice::Builtin,
            ]
        );
        // No $EDITOR: straight to builtin.
        assert_eq!(
            c.fallback_chain(EditorContext::Recast, None),
            vec![
                ext("nvim {file}", EditorOrigin::Config("recast")),
                EditorChoice::Builtin,
            ]
        );
        // Same command as $EDITOR is not tried twice.
        assert_eq!(
            c.fallback_chain(EditorContext::Recast, Some("nvim")).len(),
            2
        );
        // Builtin choice: nothing after it.
        assert_eq!(
            c.fallback_chain(EditorContext::Body, Some("vim")),
            vec![EditorChoice::Builtin]
        );
    }

    fn argv(template: &str, file: &str) -> Vec<String> {
        command_argv(template, Path::new(file))
            .unwrap()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn argv_splits_template_before_substituting() {
        assert_eq!(
            argv("code --wait {file}", "/tmp/a b.http"),
            ["code", "--wait", "/tmp/a b.http"]
        );
        assert_eq!(
            argv("ed '--opt=x y' --file={file}", "/t/f"),
            ["ed", "--opt=x y", "--file=/t/f"]
        );
        // Quoting the placeholder is harmless: still one argument.
        assert_eq!(argv("vim \"{file}\"", "/t/f g"), ["vim", "/t/f g"]);
        assert_eq!(argv("diff {file} {file}", "/f"), ["diff", "/f", "/f"]);
    }

    #[test]
    fn hostile_temp_paths_stay_one_argument() {
        for path in [
            "/tmp/x'; rm -rf ~; echo '",
            "/tmp/x\"; touch pwned; \"",
            "/tmp/$(touch pwned)`id`",
            "/tmp/a b\tc\nd",
            "/tmp/{file}",
            "/tmp/back\\slash",
        ] {
            for template in [
                "nvim {file}",
                "nvim '{file}'",
                "nvim \"{file}\"",
                "x --f={file}",
            ] {
                let a = argv(template, path);
                assert_eq!(a.len(), 2, "{template} with {path}: {a:?}");
                assert!(a[1].ends_with(path), "{template} with {path}: {a:?}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_temp_path_is_kept_byte_exact() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let path = std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe.http");
        let a = command_argv("nvim {file}", Path::new(path)).unwrap();
        assert_eq!(a[1].clone().into_vec(), b"/tmp/\xff\xfe.http");
    }

    #[test]
    fn bad_templates_are_errors_and_warnings() {
        let f = Path::new("/f");
        assert_eq!(
            command_argv("nvim '{file}", f),
            Err(EditorCommandError::Unparsable("nvim '{file}".into()))
        );
        assert_eq!(command_argv("   ", f), Err(EditorCommandError::Empty));
        assert!(matches!(
            command_argv("{file} --x", f),
            Err(EditorCommandError::FileAsProgram(_))
        ));
        let c = cfg(r#"
            recast = "nvim 'oops"
            hx = "hx \"{file}"
            "#);
        let w = c.warnings();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w.iter().any(|m| m.contains("`recast`")), "{w:?}");
        assert!(w.iter().any(|m| m.contains("`hx`")), "{w:?}");
        // Well-formed and keyword entries do not warn.
        let c = cfg(r#"
            default = "$EDITOR"
            recast = "nvim"
            body = "builtin"
            nvim = "nvim -n {file}"
            "#);
        assert!(c.warnings().is_empty(), "{:?}", c.warnings());
    }

    #[test]
    fn resolved_choices_build_argv() {
        let c = cfg(r#"
            recast = "nvim"
            nvim = "nvim -n {file}"
            "#);
        let EditorChoice::External { template, .. } = c.resolve(EditorContext::Recast, None) else {
            panic!("external expected");
        };
        assert_eq!(argv(&template, "/t/x"), ["nvim", "-n", "/t/x"]);
        let EditorChoice::External { template, .. } =
            c.resolve(EditorContext::Body, Some("code --wait"))
        else {
            // `default` is builtin, so Body resolves to it.
            return;
        };
        panic!("unexpected external {template}");
    }

    #[test]
    fn empty_entries_warn_and_fall_back() {
        let c = cfg(r#"
            recast = " "
            vim = ""
            "#);
        assert_eq!(c.warnings().len(), 2);
        assert_eq!(
            c.resolve(EditorContext::Recast, None),
            EditorChoice::Builtin
        );
        let c = cfg(r#"default = "vim""#);
        assert!(c.warnings().is_empty());
    }
}
