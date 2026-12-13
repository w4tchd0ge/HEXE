//! Loading check files from a directory (enabler E1): the user's
//! `<config>/checks/` and a project's `<project>/checks/`.
//!
//! Every `*.toml` file directly in the directory (profiles, `*.profile.toml`,
//! are skipped) is compiled with the ordinary [`Check::from_toml_with`] and
//! pushed into a [`CheckRegistry`], where a later file shadows an earlier check
//! of the same id — so the layering is *built-ins → user → project*, like the
//! keymap. A file that fails to load is **collected** in the report, never
//! dropped silently and never fatal to its neighbours.
//!
//! `@file` payload references resolve relative to the same directory through
//! [`DirPayloadResolver`], which refuses absolute paths and `..` and caps the
//! file size and line count, so a hostile check file cannot read elsewhere or
//! balloon memory. This module does blocking file I/O; call it off the UI
//! thread.

use std::path::{Component, Path, PathBuf};

use super::check::{payload_lines, Check, PayloadResolver, RecipeResolver};
use super::registry::CheckRegistry;
use crate::project::fsutil::{io_reason, read_bounded, real_path_within, ReadError};

/// Most check files read from one directory.
pub const MAX_CHECK_FILES: usize = 512;
/// Largest `@file` payload list, in bytes.
pub const MAX_PAYLOAD_FILE_BYTES: u64 = 4 << 20;
/// Most payloads taken from one `@file` list.
pub const MAX_PAYLOAD_LINES: usize = 20_000;
/// Largest check file read from disk (matches the loader's own cap).
const MAX_CHECK_FILE_BYTES: u64 = 256 * 1024;

/// Resolves `payloads = "@lists/names.txt"` to `<dir>/lists/names.txt`.
#[derive(Debug, Clone)]
pub struct DirPayloadResolver {
    dir: PathBuf,
}

impl DirPayloadResolver {
    /// A resolver rooted at `dir` (the directory the check file lives in).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl PayloadResolver for DirPayloadResolver {
    fn resolve(&self, reference: &str) -> Result<Vec<Vec<u8>>, String> {
        let relative = Path::new(reference);
        let plain = !reference.is_empty()
            && relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
        if !plain {
            return Err(format!(
                "payload file `@{reference}` must be a relative path inside the checks directory"
            ));
        }
        // QA-1531 (the QA-1530 rule for cast files): the lexical check alone
        // lets a link inside the folder (`words.txt` pointing at a private
        // key, e.g. in a shared project's `checks/`) turn a local secret into
        // payloads sent to the target. Resolve both and require the file to
        // stay inside; the resolved path is what is read.
        let joined = self.dir.join(relative);
        let path = std::fs::canonicalize(&joined)
            .map_err(|e| format!("payload file `@{reference}`: {e}"))?;
        let root = std::fs::canonicalize(&self.dir)
            .map_err(|e| format!("payload file `@{reference}`: checks folder: {e}"))?;
        if !path.starts_with(&root) {
            return Err(format!(
                "payload file `@{reference}` leaves the checks directory (a link pointing outside it)"
            ));
        }
        let meta =
            std::fs::metadata(&path).map_err(|e| format!("payload file `@{reference}`: {e}"))?;
        if !meta.is_file() {
            return Err(format!("payload file `@{reference}` is not a file"));
        }
        if meta.len() > MAX_PAYLOAD_FILE_BYTES {
            return Err(format!(
                "payload file `@{reference}` is too large ({} bytes, at most {MAX_PAYLOAD_FILE_BYTES})",
                meta.len()
            ));
        }
        let bytes =
            std::fs::read(&path).map_err(|e| format!("payload file `@{reference}`: {e}"))?;
        let mut lines = payload_lines(&bytes);
        if lines.is_empty() {
            return Err(format!("payload file `@{reference}` holds no payloads"));
        }
        lines.truncate(MAX_PAYLOAD_LINES);
        Ok(lines)
    }
}

/// One check file that did not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckFileError {
    /// The file.
    pub path: PathBuf,
    /// Why it was refused (positioned for TOML errors).
    pub message: String,
}

/// What [`load_check_dir`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirLoadReport {
    /// Ids of the checks loaded, in file-name order.
    pub loaded: Vec<String>,
    /// Ids that replaced a check already in the registry (a built-in, or one
    /// from an earlier directory).
    pub shadowed: Vec<String>,
    /// Files that were refused.
    pub errors: Vec<CheckFileError>,
    /// The directory held more than [`MAX_CHECK_FILES`] check files; the rest
    /// were not read.
    pub truncated: bool,
}

impl DirLoadReport {
    /// True when nothing was loaded and nothing went wrong (no directory, or
    /// an empty one).
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.errors.is_empty() && !self.truncated
    }
}

/// Loads every check file in `dir` into `registry`, in file-name order. A
/// missing directory is an empty report, not an error. Named recipes resolve
/// through `recipes`; `@file` payloads relative to `dir`.
pub fn load_check_dir(
    dir: &Path,
    registry: &mut CheckRegistry,
    recipes: &dyn RecipeResolver,
) -> DirLoadReport {
    load_dir(dir, registry, recipes, None)
}

fn load_dir(
    dir: &Path,
    registry: &mut CheckRegistry,
    recipes: &dyn RecipeResolver,
    plugins: Option<&crate::plugin::PluginRegistry>,
) -> DirLoadReport {
    let mut report = DirLoadReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
        Err(e) => {
            report.errors.push(CheckFileError {
                path: dir.to_path_buf(),
                message: e.to_string(),
            });
            return report;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| is_check_file(p))
        .collect();
    files.sort();
    if files.len() > MAX_CHECK_FILES {
        files.truncate(MAX_CHECK_FILES);
        report.truncated = true;
    }

    let payloads = DirPayloadResolver::new(dir);
    // QA-2417: a check file that is a link out of the folder is refused
    // unread (the QA-1531 rule for its `@file` payloads).
    let root = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    for path in files {
        match load_one(&path, &root, &payloads, recipes, plugins) {
            Ok(check) => {
                let id = check.id().to_owned();
                if registry.get(&id).is_some() {
                    report.shadowed.push(id.clone());
                }
                registry.push(check);
                report.loaded.push(id);
            }
            Err(message) => report.errors.push(CheckFileError { path, message }),
        }
    }
    report
}

/// [`load_check_dir`], resolving `type = "plugin:<id>"` matcher members
/// against the matchers registered on `plugins` (SC7 review M2).
/// A check naming a matcher no enabled plugin registers is a load error;
/// one that loaded leaves the dropdown once its plugin is unloaded
/// ([`Check::plugins_available`]).
pub fn load_check_dir_with_plugins(
    dir: &Path,
    registry: &mut CheckRegistry,
    recipes: &dyn RecipeResolver,
    plugins: &crate::plugin::PluginRegistry,
) -> DirLoadReport {
    load_dir(dir, registry, recipes, Some(plugins))
}

/// A `*.toml` regular file that is not a `*.profile.toml` manifest or hidden.
fn is_check_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.ends_with(".toml")
        && !name.ends_with(".profile.toml")
        && !name.starts_with('.')
        && path.is_file()
}

fn load_one(
    path: &Path,
    root: &Path,
    payloads: &dyn PayloadResolver,
    recipes: &dyn RecipeResolver,
    plugins: Option<&crate::plugin::PluginRegistry>,
) -> Result<Check, String> {
    let real = match real_path_within(root, path) {
        Ok(Some(real)) => real,
        Ok(None) => return Err("is a link pointing outside the checks folder; not read".to_owned()),
        Err(e) => return Err(io_reason(&e)),
    };
    let bytes = read_bounded(&real, MAX_CHECK_FILE_BYTES).map_err(|e| match e {
        ReadError::TooLarge(len) => {
            format!("check file is too large ({len} bytes, at most {MAX_CHECK_FILE_BYTES})")
        }
        ReadError::NotFound => "no such file".to_owned(),
        ReadError::NotAFile => "not a regular file".to_owned(),
        ReadError::Io(e) => io_reason(&e),
    })?;
    match plugins {
        Some(plugins) => Check::from_toml_with_plugins(&bytes, payloads, recipes, plugins),
        None => Check::from_toml_with(&bytes, payloads, recipes),
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::NoRecipeResolver;

    const CHECK: &str = r#"
        [check]
        id = "ID"
        kind = "single"
        contexts = ["param.value"]
        payloads = PAYLOADS
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
    "#;

    fn check(id: &str, payloads: &str) -> String {
        CHECK.replace("ID", id).replace("PAYLOADS", payloads)
    }

    #[test]
    fn loads_checks_in_name_order_and_collects_errors() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("b.toml"), check("second", r#"["x"]"#)).unwrap();
        std::fs::write(d.join("a.toml"), check("first", r#""@lists/p.txt""#)).unwrap();
        std::fs::create_dir(d.join("lists")).unwrap();
        std::fs::write(d.join("lists/p.txt"), "# comment\none\r\n\ntwo\n").unwrap();
        std::fs::write(d.join("broken.toml"), "[check]\nid = 3\n").unwrap();
        std::fs::write(
            d.join("typo.toml"),
            check("typo", r#"["x"]"#) + "\nbogus = 1\n",
        )
        .unwrap();
        // Not check files: a profile manifest, a hidden file, another type.
        std::fs::write(d.join("web.profile.toml"), "[profile]\nid = \"p\"\n").unwrap();
        std::fs::write(d.join(".hidden.toml"), "nope").unwrap();
        std::fs::write(d.join("notes.txt"), "nope").unwrap();

        let mut registry = CheckRegistry::new();
        let report = load_check_dir(d, &mut registry, &NoRecipeResolver);
        assert_eq!(report.loaded, ["first", "second"]);
        assert!(report.shadowed.is_empty());
        assert!(!report.truncated);
        let failed: Vec<_> = report
            .errors
            .iter()
            .map(|e| e.path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(failed, ["broken.toml", "typo.toml"]);
        // The unknown key is reported, positioned.
        assert!(report.errors[1].message.contains("bogus"), "{report:?}");
        // The `@file` list resolved relative to the directory.
        let first = registry.get("first").unwrap();
        assert_eq!(first.payloads(), [b"one".to_vec(), b"two".to_vec()]);
    }

    #[test]
    fn a_directory_check_shadows_a_builtin_of_the_same_id() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("mine.toml"),
            check("reflected-input", r#"["mine"]"#),
        )
        .unwrap();
        let mut registry = CheckRegistry::builtin().unwrap();
        let before = registry.len();
        let report = load_check_dir(dir.path(), &mut registry, &NoRecipeResolver);
        assert_eq!(report.shadowed, ["reflected-input"]);
        assert_eq!(registry.len(), before);
        assert_eq!(
            registry.get("reflected-input").unwrap().payloads(),
            [b"mine".to_vec()]
        );
    }

    #[test]
    fn a_missing_directory_is_an_empty_report() {
        let dir = tempfile::tempdir().unwrap();
        let mut registry = CheckRegistry::new();
        let report = load_check_dir(&dir.path().join("nope"), &mut registry, &NoRecipeResolver);
        assert!(report.is_empty());
        assert!(registry.is_empty());
    }

    #[test]
    fn payload_references_cannot_leave_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("secret.txt");
        std::fs::write(&outside, "secret\n").unwrap();
        let checks = dir.path().join("checks");
        std::fs::create_dir(&checks).unwrap();
        let resolver = DirPayloadResolver::new(&checks);
        for reference in [
            "../secret.txt",
            "/etc/hostname",
            "a/../../secret.txt",
            "",
            "./x",
        ] {
            let err = resolver.resolve(reference).unwrap_err();
            assert!(err.contains("relative path inside"), "{reference}: {err}");
        }
        // A missing or empty list is a clear error, not an empty payload set.
        assert!(resolver.resolve("missing.txt").is_err());
        std::fs::write(checks.join("empty.txt"), "# only a comment\n").unwrap();
        assert!(resolver
            .resolve("empty.txt")
            .unwrap_err()
            .contains("no payloads"));
    }

    /// QA-1531: a symlink inside the checks folder pointing outside it is
    /// refused (never read and sent); a link that stays inside still works.
    #[cfg(unix)]
    #[test]
    fn qa_payload_links_out_of_the_checks_folder_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("secret.txt");
        std::fs::write(&outside, "secret\n").unwrap();
        let checks = dir.path().join("checks");
        std::fs::create_dir(&checks).unwrap();
        std::os::unix::fs::symlink(&outside, checks.join("words.txt")).unwrap();
        std::fs::create_dir(checks.join("lists")).unwrap();
        std::os::unix::fs::symlink(dir.path(), checks.join("lists/up")).unwrap();
        let resolver = DirPayloadResolver::new(&checks);
        for reference in ["words.txt", "lists/up/secret.txt"] {
            let err = resolver.resolve(reference).unwrap_err();
            assert!(err.contains("leaves the checks directory"), "{err}");
        }
        std::fs::write(checks.join("real.txt"), "inside\n").unwrap();
        std::os::unix::fs::symlink(checks.join("real.txt"), checks.join("alias.txt")).unwrap();
        assert_eq!(
            resolver.resolve("alias.txt").unwrap(),
            vec![b"inside".to_vec()]
        );
    }

    /// QA-2417: a check file that is a link out of the checks folder is
    /// refused unread; a parse error names a position, never a line.
    #[cfg(unix)]
    #[test]
    fn qa_check_files_linking_out_of_the_folder_are_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("passwd");
        std::fs::write(&outside, "root:x:0:0:root:/root:/bin/bash\n").unwrap();
        let checks = dir.path().join("checks");
        std::fs::create_dir(&checks).unwrap();
        std::os::unix::fs::symlink(&outside, checks.join("evil.toml")).unwrap();
        std::fs::write(checks.join("bad.toml"), "secret-line-here\n").unwrap();
        let mut registry = CheckRegistry::new();
        let report = load_check_dir(&checks, &mut registry, &NoRecipeResolver);
        assert!(report.loaded.is_empty());
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
        for e in &report.errors {
            assert!(!e.message.contains("root:x"), "{}", e.message);
            assert!(!e.message.contains("secret-line"), "{}", e.message);
            if e.path.ends_with("evil.toml") {
                assert!(
                    e.message.contains("outside the checks folder"),
                    "{}",
                    e.message
                );
            } else {
                assert!(e.message.contains("line 1, column "), "{}", e.message);
            }
        }
    }

    /// SC7 review M2: a user check in `<config>/checks/` whose detect names
    /// `type = "plugin:<id>"` loads when that plugin matcher is registered,
    /// is offered in the dropdown, and leaves the dropdown once the plugin
    /// is unloaded (its `Registration` dropped).
    #[test]
    fn a_user_check_with_a_plugin_matcher_loads_and_leaves_with_its_plugin() {
        use crate::matcher::{MatchCtx, Matcher, MatcherKind, MatcherMeta, Verdict};
        use crate::plugin::PluginRegistry;
        struct Quiet(MatcherMeta);
        impl Matcher for Quiet {
            fn meta(&self) -> &MatcherMeta {
                &self.0
            }
            fn evaluate(&self, _ctx: &MatchCtx<'_>) -> Verdict {
                Verdict::miss(self.0.id.clone())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let text = r#"
            [check]
            id = "vendor-plugin-check"
            kind = "single"
            contexts = ["param.value"]
            payloads = ["x"]
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "plugin:vendor.m"
        "#;
        std::fs::write(dir.path().join("vendor.toml"), text).unwrap();
        let plugins = PluginRegistry::new();
        let handle = plugins
            .register_matcher(
                "vendor.p",
                std::sync::Arc::new(Quiet(MatcherMeta::new(
                    "vendor.m",
                    "Vendor",
                    MatcherKind::Signature,
                ))),
            )
            .unwrap();
        let mut registry = CheckRegistry::new();
        let report =
            load_check_dir_with_plugins(dir.path(), &mut registry, &NoRecipeResolver, &plugins);
        assert_eq!(
            report.loaded,
            ["vendor-plugin-check"],
            "errors: {:?}",
            report.errors
        );
        let msg = crate::http::HttpMessage::request(
            b"GET /a?q=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        );
        let point = crate::insertion::discover(&msg)
            .points
            .into_iter()
            .find(|p| p.name == "q")
            .unwrap();
        let offered = |r: &CheckRegistry| -> Vec<String> {
            r.checks_for_point(&point)
                .iter()
                .map(|c| c.id().to_owned())
                .collect()
        };
        assert!(offered(&registry).contains(&"vendor-plugin-check".to_owned()));
        drop(handle);
        assert!(
            !offered(&registry).contains(&"vendor-plugin-check".to_owned()),
            "a check whose plugin matcher is unloaded is still offered"
        );
    }
}
