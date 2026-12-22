//! The **hunt-prompt library** (Phase AT, AT4): the staged per-attack-class
//! hunt-methodology files, wired into HEXE as a bundled, loadable prompt
//! library — the analogue of how the scanner ships and layers `checks/*.toml`
//! ([`crate::scanner`]).
//!
//! Each file is **methodology a Hunt agent reads**, not a scanner check. The
//! scanner's compiled checks are the automated floor; these prompts are the
//! human-style hunt a reasoning agent runs on top of them, and each class names
//! the HEXE checks it leans on (via the Tier-2 `run_check` tool). The content is
//! adapted from Cloudflare's MIT-licensed `security-audit-skill` and reframed for
//! HEXE's black-box DAST model (see [`ATTRIBUTION`], the bundled
//! `prompts/LICENSE-MIT` and `THIRD_PARTY_NOTICES.md`).
//!
//! **Strict scope: data + loading + pure composition only.** This module adds no
//! request sending, no model loop and no autonomy. It is the prompt knowledge
//! base and its loader:
//!
//! - [`HuntPrompt`] / [`HuntPromptLibrary`] model the bundled text, each class's
//!   declared `run_check` ids, and a [`ScanClass`] gating association.
//! - [`HuntPromptLibrary::builtin`] bundles `_core-discipline.md` plus the ten
//!   class files with [`include_str!`]; [`HuntPromptLibrary::load_dir`] layers
//!   `<config>/prompts/*.md` then `<project>/prompts/*.md` over them with id
//!   shadowing, exactly like [`crate::scanner::loader`].
//! - [`HuntPromptLibrary::hunt_task_prompt`] is the **pure composer**: it
//!   prepends the core-discipline text to the chosen class file (the harness
//!   prepends it to each Hunt task). No model call.
//! - [`CoverageCell`] and [`cells_for`] are the **pure, bounded** coverage-cell
//!   model (`node × insertion Context × attack class`). The live graph-query
//!   Recon driver and any dispatch are **out of scope** (roadmap AT5); this is
//!   the type and the enumerator, with a typed seam for that follow-up.
//!
//! Nothing here contacts the target or calls a model. Loading is bounded file
//! IO that never panics on a hostile, oversized or malformed prompt file.

use std::path::Path;

use crate::insertion::Context;
use crate::plugin::scanner::ScanClass;
use crate::project::fsutil::{io_reason, read_bounded, real_path_within, ReadError};

/// Attribution for the bundled prompt text, carried per the MIT licence terms.
/// The full notice lives alongside the prompts in `prompts/LICENSE-MIT`.
pub const ATTRIBUTION: &str = "Ported from Cloudflare's security-audit-skill \
    (https://github.com/cloudflare/security-audit-skill), MIT-licensed, \
    Copyright (c) 2025-2026 Cloudflare, Inc. Adapted for HEXE's DAST model.";

/// The MIT licence text covering the bundled prompt content.
pub const LICENSE_MIT: &str = include_str!("prompts/LICENSE-MIT");

/// Port version stamped on each composed Hunt task so a later re-port is
/// diffable against prior findings (README: `hunt-prompts/v1`).
pub const PORT_VERSION: &str = "hunt-prompts/v1";

/// The id of the shared discipline prompt prepended to every Hunt task.
pub const CORE_DISCIPLINE_ID: &str = "_core-discipline";

/// Largest prompt file read from disk; a larger one is skipped with a reason.
pub const MAX_PROMPT_FILE_BYTES: u64 = 256 * 1024;
/// Most prompt files read from one directory.
pub const MAX_PROMPT_FILES: usize = 256;
/// Hard ceiling on cells produced by [`cells_for`] (bounded enumeration).
pub const MAX_COVERAGE_CELLS: usize = 100_000;

/// Where a loaded [`HuntPrompt`] came from (the layering order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSource {
    /// Bundled into the binary with `include_str!`.
    Builtin,
    /// `<config>/prompts/*.md` (yours, for every project).
    Config,
    /// `<project>/prompts/*.md` (this engagement only).
    Project,
}

/// One attack-class hunt-methodology prompt: the id, title, text, the
/// `run_check` check ids it names, and a [`ScanClass`] gating association.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuntPrompt {
    id: String,
    title: String,
    body: String,
    checks: Vec<String>,
    class: ScanClass,
    source: PromptSource,
}

impl HuntPrompt {
    /// Stable id (the file stem: `injection`, `access-control-and-logic`, …).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Human-readable title (the first `# …` heading of the file).
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The methodology text, as in the file.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The `run_check` check ids this class names in its "HEXE checks to lean
    /// on" section, in document order, de-duplicated. May be empty for a class
    /// that declares none (e.g. `source-only-classes`).
    pub fn checks(&self) -> &[String] {
        &self.checks
    }

    /// The intrusiveness level of this class's guidance. A class whose guidance
    /// could be [`ScanClass::Intrusive`] stays gated (see [`is_gated`]); no
    /// built-in class is intrinsically intrusive today, but a project prompt or
    /// a later re-classification can be, and the enumerator honours it.
    ///
    /// [`is_gated`]: Self::is_gated
    pub fn class(&self) -> ScanClass {
        self.class
    }

    /// Whether this prompt was bundled, user-level, or project-level.
    pub fn source(&self) -> PromptSource {
        self.source
    }

    /// True when this class's guidance is intrusive and so must not be enumerated
    /// unless the operator has enabled intrusive checks. The actual intrusive
    /// *probe* is always gated below the prompt by the scanner and the
    /// [`ScopeCage`](crate::apprentice::cage::ScopeCage); this is the prompt-layer
    /// reflection of that gate.
    pub fn is_gated(&self) -> bool {
        self.class == ScanClass::Intrusive
    }
}

/// A bundled built-in class: `(id, ScanClass, source text)`.
type Builtin = (&'static str, ScanClass, &'static str);

/// The shared discipline prompt, bundled. The harness prepends it to every Hunt
/// task ([`HuntPromptLibrary::hunt_task_prompt`]).
const CORE_DISCIPLINE_SRC: &str = include_str!("prompts/_core-discipline.md");

/// The ten built-in attack-class prompts: `(id, class, text)`. Every file is
/// bundled with `include_str!`, mirroring `scanner::check::BUILTIN_CHECKS`.
/// `source-only-classes` observes/infers only ([`ScanClass::Passive`]); the
/// rest drive active, caged probes ([`ScanClass::Active`]). None is intrinsically
/// [`ScanClass::Intrusive`] — the discipline forbids intrusive probes unless the
/// operator has enabled them, and that gate lives below the prompt.
const BUILTIN_CLASSES: &[Builtin] = &[
    (
        "injection",
        ScanClass::Active,
        include_str!("prompts/injection.md"),
    ),
    (
        "access-control-and-logic",
        ScanClass::Active,
        include_str!("prompts/access-control-and-logic.md"),
    ),
    (
        "web-protocol-and-auth",
        ScanClass::Active,
        include_str!("prompts/web-protocol-and-auth.md"),
    ),
    (
        "client-side",
        ScanClass::Active,
        include_str!("prompts/client-side.md"),
    ),
    (
        "ai-and-llm",
        ScanClass::Active,
        include_str!("prompts/ai-and-llm.md"),
    ),
    (
        "protocols-rpc-and-messaging",
        ScanClass::Active,
        include_str!("prompts/protocols-rpc-and-messaging.md"),
    ),
    (
        "data-isolation",
        ScanClass::Active,
        include_str!("prompts/data-isolation.md"),
    ),
    (
        "resource-and-availability",
        ScanClass::Active,
        include_str!("prompts/resource-and-availability.md"),
    ),
    (
        "obvious-exposures",
        ScanClass::Active,
        include_str!("prompts/obvious-exposures.md"),
    ),
    (
        "source-only-classes",
        ScanClass::Passive,
        include_str!("prompts/source-only-classes.md"),
    ),
];

/// One prompt file that did not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptFileError {
    /// The file.
    pub path: std::path::PathBuf,
    /// Why it was refused.
    pub message: String,
}

/// What [`HuntPromptLibrary::load_dir`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirLoadReport {
    /// Ids of the prompts loaded, in file-name order.
    pub loaded: Vec<String>,
    /// Ids that replaced a prompt already in the library (a built-in, or one
    /// from an earlier directory).
    pub shadowed: Vec<String>,
    /// Files that were refused (skipped with a reason, never fatal).
    pub errors: Vec<PromptFileError>,
    /// The directory held more than [`MAX_PROMPT_FILES`] files; the rest were
    /// not read.
    pub truncated: bool,
}

impl DirLoadReport {
    /// True when nothing was loaded and nothing went wrong (no directory, or an
    /// empty one).
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.errors.is_empty() && !self.truncated
    }
}

/// The set of loaded hunt prompts: the shared discipline plus the attack-class
/// files. Built from the bundled built-ins ([`HuntPromptLibrary::builtin`]); a
/// project layers its own over them with id shadowing ([`load_dir`]).
///
/// [`load_dir`]: Self::load_dir
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuntPromptLibrary {
    core: HuntPrompt,
    classes: Vec<HuntPrompt>,
}

impl HuntPromptLibrary {
    /// The bundled built-in library: `_core-discipline.md` plus the ten class
    /// files, parsed for their titles and declared check ids. Pure, infallible,
    /// static — the bundled files are known-good.
    pub fn builtin() -> Self {
        let core = parse_prompt(
            CORE_DISCIPLINE_ID,
            ScanClass::Passive,
            CORE_DISCIPLINE_SRC,
            PromptSource::Builtin,
        );
        let classes = BUILTIN_CLASSES
            .iter()
            .map(|&(id, class, src)| parse_prompt(id, class, src, PromptSource::Builtin))
            .collect();
        Self { core, classes }
    }

    /// The shared discipline prompt (prepended to every Hunt task).
    pub fn core_discipline(&self) -> &HuntPrompt {
        &self.core
    }

    /// Every attack-class prompt, in load order (built-ins first, then the order
    /// they were layered). The core discipline is **not** included.
    pub fn classes(&self) -> &[HuntPrompt] {
        &self.classes
    }

    /// The attack-class prompt with id `id`, if loaded.
    pub fn class(&self, id: &str) -> Option<&HuntPrompt> {
        self.classes.iter().find(|p| p.id == id)
    }

    /// The classes whose guidance the operator permits to be enumerated. With
    /// `allow_intrusive = false` (the default posture), [`ScanClass::Intrusive`]
    /// classes are excluded — the prompt-layer reflection of the intrusive-check
    /// gate. The actual probe is always gated below the prompt regardless.
    pub fn classes_allowing(&self, allow_intrusive: bool) -> Vec<&HuntPrompt> {
        self.classes
            .iter()
            .filter(|p| allow_intrusive || !p.is_gated())
            .collect()
    }

    /// Adds `prompt`, replacing any earlier class with the same id (a later layer
    /// shadows an earlier one, like keymap/check layers). A prompt whose id is
    /// [`CORE_DISCIPLINE_ID`] replaces the shared discipline.
    fn push(&mut self, prompt: HuntPrompt) -> bool {
        if prompt.id == CORE_DISCIPLINE_ID {
            let shadowed = true;
            self.core = prompt;
            return shadowed;
        }
        if let Some(slot) = self.classes.iter_mut().find(|p| p.id == prompt.id) {
            *slot = prompt;
            true
        } else {
            self.classes.push(prompt);
            false
        }
    }

    /// Layers every `*.md` prompt file in `dir` over this library, in file-name
    /// order, a later file shadowing an earlier prompt of the same id. A missing
    /// directory is an empty report, not an error. Bounded file IO; a file that
    /// is too large, not UTF-8, a link out of the folder, or empty is skipped
    /// with a reason and never panics. `source` tags where the layer came from.
    ///
    /// This does blocking file IO; call it off the UI thread.
    pub fn load_dir(&mut self, dir: &Path, source: PromptSource) -> DirLoadReport {
        let mut report = DirLoadReport::default();
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
            Err(e) => {
                report.errors.push(PromptFileError {
                    path: dir.to_path_buf(),
                    message: e.to_string(),
                });
                return report;
            }
        };
        let mut files: Vec<std::path::PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| is_prompt_file(p))
            .collect();
        files.sort();
        if files.len() > MAX_PROMPT_FILES {
            files.truncate(MAX_PROMPT_FILES);
            report.truncated = true;
        }

        let root = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        for path in files {
            match load_one(&path, &root, source) {
                Ok(prompt) => {
                    let id = prompt.id.clone();
                    if self.push(prompt) {
                        report.shadowed.push(id.clone());
                    }
                    report.loaded.push(id);
                }
                Err(message) => report.errors.push(PromptFileError { path, message }),
            }
        }
        report
    }

    /// The **pure composer**: the core discipline text followed by the chosen
    /// class's text — what the harness hands one Hunt agent task ("the harness
    /// prepends it to each Hunt task"). Returns `None` for an unknown class id.
    /// No model call, no IO.
    pub fn hunt_task_prompt(&self, class_id: &str) -> Option<String> {
        let class = self.class(class_id)?;
        Some(format!("{}\n\n{}", self.core.body, class.body))
    }
}

/// A `*.md` regular file that is not hidden.
fn is_prompt_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.ends_with(".md") && !name.starts_with('.') && path.is_file()
}

/// Reads and parses one prompt file, refusing a link out of the folder, a file
/// that is too large, not a regular file, not UTF-8, or empty.
fn load_one(path: &Path, root: &Path, source: PromptSource) -> Result<HuntPrompt, String> {
    let real = match real_path_within(root, path) {
        Ok(Some(real)) => real,
        Ok(None) => {
            return Err("is a link pointing outside the prompts folder; not read".to_owned())
        }
        Err(e) => return Err(io_reason(&e)),
    };
    let bytes = read_bounded(&real, MAX_PROMPT_FILE_BYTES).map_err(|e| match e {
        ReadError::TooLarge(len) => {
            format!("prompt file is too large ({len} bytes, at most {MAX_PROMPT_FILE_BYTES})")
        }
        ReadError::NotFound => "no such file".to_owned(),
        ReadError::NotAFile => "not a regular file".to_owned(),
        ReadError::Io(e) => io_reason(&e),
    })?;
    let text = String::from_utf8(bytes).map_err(|_| "prompt file is not UTF-8".to_owned())?;
    if text.trim().is_empty() {
        return Err("prompt file is empty".to_owned());
    }
    let id =
        prompt_id_from_path(path).ok_or_else(|| "prompt file has no readable name".to_owned())?;
    // A loaded class defaults to `Active` (it may guide a caged send); the core
    // discipline is observational. Intrusive classification is not read from
    // markdown — an intrusive probe stays gated below the prompt regardless.
    let class = if id == CORE_DISCIPLINE_ID {
        ScanClass::Passive
    } else {
        ScanClass::Active
    };
    Ok(parse_prompt(&id, class, &text, source))
}

/// The id for a loaded prompt: its file stem (without `.md`).
fn prompt_id_from_path(path: &Path) -> Option<String> {
    let stem = path.file_stem().and_then(|s| s.to_str())?;
    if stem.is_empty() {
        return None;
    }
    Some(stem.to_owned())
}

/// Parses a prompt's title and declared check ids out of its markdown body.
/// Never panics; a file lacking a title or a checks section yields sensible
/// defaults (the id as the title, no checks).
fn parse_prompt(id: &str, class: ScanClass, body: &str, source: PromptSource) -> HuntPrompt {
    let title = parse_title(body).unwrap_or_else(|| id.to_owned());
    let checks = parse_checks(body);
    HuntPrompt {
        id: id.to_owned(),
        title,
        body: body.to_owned(),
        checks,
        class,
        source,
    }
}

/// The first `# …` level-1 heading, trimmed, if any.
fn parse_title(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let title = rest.trim();
            if !title.is_empty() {
                return Some(title.to_owned());
            }
        }
    }
    None
}

/// The `run_check` check ids named in the "HEXE checks to lean on" section:
/// every backtick-delimited token in that section shaped like a check id
/// (lowercase ASCII / digits with at least one hyphen — which every built-in
/// check id is, and no insertion-Context label or plain word like `custom` is),
/// in document order, de-duplicated. A file without the section yields an empty
/// list. Robust and panic-free on any input.
fn parse_checks(body: &str) -> Vec<String> {
    let section = checks_section(body);
    let mut out: Vec<String> = Vec::new();
    for token in backtick_tokens(section) {
        if looks_like_check_id(token) && !out.iter().any(|c| c == token) {
            out.push(token.to_owned());
        }
    }
    out
}

/// The text of the "## HEXE checks to lean on" section, from its heading to the
/// next `## ` heading (or the end of the file). Empty when the section is absent.
fn checks_section(body: &str) -> &str {
    const HEADING: &str = "## HEXE checks to lean on";
    let Some(start) = body.find(HEADING) else {
        return "";
    };
    // Begin after the heading line itself.
    let after = &body[start + HEADING.len()..];
    let rest_start = start + HEADING.len();
    // Find the next level-2 heading at a line start.
    let mut idx = 0;
    for line in after.split_inclusive('\n') {
        let line_offset = idx;
        idx += line.len();
        if line.trim_start().starts_with("## ") {
            return &body[rest_start..rest_start + line_offset];
        }
    }
    after
}

/// Every maximal run of text between a pair of backticks in `section`, in order.
/// An unterminated backtick ends the scan (no panic).
fn backtick_tokens(section: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = section.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != b'`' {
                j += 1;
            }
            if j >= bytes.len() {
                break; // unterminated: stop
            }
            if j > start {
                out.push(&section[start..j]);
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// A check-id shape: non-empty, lowercase ASCII letters / digits / hyphens, with
/// at least one hyphen and no leading/trailing hyphen. Every bundled check id
/// (`reflected-input`, `time-blind`, `error-dialect-sql`, …) matches; an
/// insertion-Context label (`param.value`), a plain word (`custom`) or anything
/// with other punctuation does not.
fn looks_like_check_id(token: &str) -> bool {
    if token.is_empty() || token.starts_with('-') || token.ends_with('-') {
        return false;
    }
    let mut has_hyphen = false;
    for c in token.chars() {
        match c {
            'a'..='z' | '0'..='9' => {}
            '-' => has_hyphen = true,
            _ => return false,
        }
    }
    has_hyphen
}

/// One **coverage cell**: a `(graph node × insertion Context × attack class)`
/// triple the Recon stage produces and the Hunt stage hands to one agent task.
///
/// This is a **pure data type** generic over the node reference, so this module
/// stays decoupled from the entity graph. The live graph-query Recon driver that
/// fills `node` from the store, and any dispatch of a cell, are the roadmap AT5
/// follow-up; [`cells_for`] is the pure enumerator and the typed seam for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageCell<N> {
    /// The graph node the cell covers (a host, service, endpoint, or parameter).
    pub node: N,
    /// Where bytes go — the insertion [`Context`].
    pub context: Context,
    /// The attack-class id (a [`HuntPrompt::id`]).
    pub class: String,
}

/// Enumerates the coverage cells for the cartesian product of `nodes`,
/// `contexts`, and `classes`, in node-major then context-major then class order.
/// **Pure and bounded**: the output is capped at [`MAX_COVERAGE_CELLS`] (a
/// hostile Recon input cannot balloon memory); gating is the caller's choice of
/// `classes` (pass [`HuntPromptLibrary::classes_allowing`] to exclude intrusive
/// classes). No graph query, no dispatch — the AT5 driver supplies the nodes.
pub fn cells_for<N: Clone>(
    nodes: &[N],
    contexts: &[Context],
    classes: &[&HuntPrompt],
) -> Vec<CoverageCell<N>> {
    let mut out = Vec::new();
    'outer: for node in nodes {
        for context in contexts {
            for class in classes {
                if out.len() >= MAX_COVERAGE_CELLS {
                    break 'outer;
                }
                out.push(CoverageCell {
                    node: node.clone(),
                    context: context.clone(),
                    class: class.id().to_owned(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
