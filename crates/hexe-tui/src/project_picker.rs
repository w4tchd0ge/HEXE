//! The project picker overlay (V0): New project…, Open project… and Recent
//! projects. A palette-like box: a text line (a name or a path) over a list
//! of rows, filtered as you type.
//!
//! - **New**: one row, `Create project <name>` (under the data directory)
//!   or `Create project in <path>`, `Open <name> · exists already` for a
//!   name taken, or a disabled row saying why not (bad name). With nothing
//!   typed the row creates the project named by today's date (the line's
//!   placeholder), or `<date>-2` … when that name is taken.
//! - **Open**: projects under the data directory and recent ones, filtered;
//!   a typed path adds `Open <path>` first.
//! - **Recent**: the recent list only, newest first.
//! - **Startup**: the startup prompt (`[startup] mode = "prompt"`): a
//!   temporary project first, then the recent and known projects, then
//!   New's own empty-line row (`Create project <date>`, QA-2917); a typed
//!   path (open or create) and a typed new name.
//! - **Save as**: Save project as… (a temporary project only): one row,
//!   `Save as <name>` or `Save in <path>`, or a disabled row saying why
//!   not.
//!
//! With nothing pickable a disabled first row says what to do instead
//! (`No other projects yet · New project… creates one`, `No matching
//! projects · …`; `docs/ux/projects.md` §8).
//!
//! Picking a row does not switch yet: the app has the engine check the
//! target off the UI thread while the picker shows `Checking…` (input but
//! Esc ignored), then asks to confirm the restart (see [`crate::project`]).
//! A refusal shows as a disabled first row with the typed text kept, worded
//! for the full row width (paths cut from the left, a pid never cut; UX
//! V0-3) and drawn in `danger` (`warn` when the project is merely open
//! elsewhere; UX V0-2). The same words, held to 44 cells, are the toast
//! when the picker is closed ([`refusal_copy`]). The
//! list comes from the startup snapshot in [`ProjectInfo`]; the picker
//! itself does no I/O.

use std::path::{Path, PathBuf};

use hexe_core::project::{self, OpenMode};

use crate::action::{Action, ScrollDir};
use crate::engine::ProjectRefusal;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::LineInput;
use crate::palette::fuzzy_match;
use crate::project::{classify, Choice, ProjectInfo};
use crate::toast::ToastLevel;

/// Longest text kept.
const MAX_QUERY_CHARS: usize = 200;
/// Rows moved by page up / page down.
const PAGE: usize = 8;
/// The last suffix tried for a date name already taken (`2026-12-13-99`).
const DATE_NAME_TRIES: u32 = 99;

/// Which picker this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// New project….
    New,
    /// Open project….
    Open,
    /// Recent projects.
    Recent,
    /// The startup prompt (no project open yet).
    Startup,
    /// Save project as… (the open project is temporary).
    SaveAs,
}

impl Mode {
    /// The overlay title.
    pub fn title(self) -> &'static str {
        match self {
            Mode::New => "New project",
            Mode::Open => "Open project",
            Mode::Recent => "Recent projects",
            Mode::Startup => "Open a project",
            Mode::SaveAs => "Save project as",
        }
    }

    /// Muted text in the empty input line; `None` for New project, whose
    /// placeholder is today's date ([`ProjectPicker::placeholder`]).
    fn placeholder(self) -> Option<&'static str> {
        match self {
            Mode::New => None,
            Mode::Open => Some("Type to filter, or a path"),
            Mode::Recent => Some("Type to filter"),
            Mode::Startup => Some("Type to filter, a new name, or a path"),
            Mode::SaveAs => Some("Type a name, or a path for a folder elsewhere"),
        }
    }
}

/// A project to switch to, once checked and confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Its directory (may be relative or start with `~` expanded).
    pub path: PathBuf,
    /// Must it exist, or not.
    pub mode: OpenMode,
    /// The parent is the projects root (created on open).
    pub parent_made_on_open: bool,
    /// How to name it in the confirmation.
    pub label: String,
    /// A new temporary project (the startup prompt): `path` is the folder
    /// temporary projects live in, `mode` is ignored.
    pub temporary: bool,
}

/// One row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Main text.
    pub label: String,
    /// Muted text after it (the path, `open now`).
    pub detail: String,
    /// What picking it does; `None`: a disabled row.
    pub target: Option<Target>,
    /// How it is drawn.
    pub kind: RowKind,
}

/// How a [`Row`] is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    /// Label, then the detail cut from the right.
    Plain,
    /// The detail is a path: cut from the left, so its distinguishing
    /// tail shows (QA-69).
    PathDetail,
    /// A refused pick: worded again for the row's width and drawn in the
    /// refusal's colour (the label holds the 44-cell toast form).
    Refusal(Refusal),
    /// [`RowKind::Refusal`] for a missing project while a `Create project
    /// …` row is listed below it: the words name that row (CQ-8).
    RefusalCreateBelow(Refusal),
}

/// A refused pick, kept so it can be worded for any width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: ProjectRefusal,
    /// How the user named the project.
    pub label: String,
}

impl Refusal {
    /// The words in at most `cells` cells, and how loud.
    pub fn copy(&self, cells: u16) -> (String, ToastLevel) {
        refusal_copy(&self.why, &self.label, cells)
    }

    /// [`Refusal::copy`] for a row above a `Create project …` row: a
    /// missing project names that row, not the `New project…` command the
    /// prompt does not list (CQ-8).
    pub fn copy_create_below(&self, cells: u16) -> (String, ToastLevel) {
        match &self.why {
            ProjectRefusal::NotFound(p) => (
                with_path("No project at ", p, CREATE_BELOW, cells),
                ToastLevel::Error,
            ),
            _ => self.copy(cells),
        }
    }
}

/// The tail of a missing-project refusal above a `Create project …` row.
const CREATE_BELOW: &str = " · Create project below creates it";

/// True for a row that creates a project to keep (not the temporary one).
fn creates(row: &Row) -> bool {
    row.target
        .as_ref()
        .is_some_and(|t| t.mode == OpenMode::Create && !t.temporary)
}

/// Longest refusal toast (cells, `shell.md` §5).
pub const REFUSAL_CELLS: u16 = 44;

/// Hidden characters (controls, bidi, zero-width) as `·`: names and paths
/// come from the user or the disk.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                '·'
            } else {
                c
            }
        })
        .collect()
}

/// `before` + `path` (cut from the left) + `after`, in `cells`.
fn with_path(before: &str, path: &Path, after: &str, cells: u16) -> String {
    let fixed = crate::ui::width(before).saturating_add(crate::ui::width(after));
    let room = cells.saturating_sub(fixed).max(4);
    let p = crate::ui::ellipsize_left(&sanitize(&path.display().to_string()), room);
    crate::ui::ellipsize(&format!("{before}{p}{after}"), cells)
}

/// `label` (cut on the right) + `after`, in `cells`. `after` (which holds
/// the pid) is never cut while it fits at all (QA-69).
fn with_label(label: &str, after: &str, cells: u16) -> String {
    let room = cells.saturating_sub(crate::ui::width(after)).max(1);
    let l = crate::ui::ellipsize(&sanitize(label), room);
    crate::ui::ellipsize(&format!("{l}{after}"), cells)
}

/// The words for a refused switch (`docs/ux/projects.md` §8) in at most
/// `cells` cells, and how loud.
pub fn refusal_copy(why: &ProjectRefusal, label: &str, cells: u16) -> (String, ToastLevel) {
    use ProjectRefusal as R;
    let err = |s| (s, ToastLevel::Error);
    let path = |before: &str, p: &Path, after: &str| with_path(before, p, after, cells);
    let named = |after: &str| with_label(label, after, cells);
    match why {
        R::NotFound(p) => err(path("No project at ", p, " · New project… creates it")),
        R::NotAProject(p) => err(path("", p, " is not a hexe project")),
        R::NotOwned(p) => err(path("", p, " belongs to another user")),
        R::Exists(p) => err(path("", p, " exists already · Open project…")),
        R::NoParent(p) => err(path("Cannot create ", p, " · no parent folder")),
        R::TooNew => err(named(" needs a newer hexe")),
        R::Foreign(p) => err(path("", p, " is not hexe's")),
        R::Locked(Some(pid)) => (
            named(&format!(" is open in another hexe · pid {pid}")),
            ToastLevel::Warn,
        ),
        R::Locked(None) => (named(" is open in another hexe"), ToastLevel::Warn),
        R::PermissionDenied(p) => err(path("Cannot open ", p, " · permission denied")),
        R::Other { path: p, .. } => err(path("Cannot open ", p, " · see the log")),
    }
}

/// What an action did to the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close.
    Close,
    /// Close and switch to this project (after the check and confirm).
    Pick(Target),
    /// Close and open the quit dialog.
    Quit,
}

/// The picker's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPicker {
    /// Which picker.
    pub mode: Mode,
    /// The text line.
    pub query: LineInput,
    /// The selected row.
    pub selected: usize,
    /// A picked row is being checked off the UI thread: the picker shows
    /// `Checking…` and ignores input but Esc.
    pub checking: bool,
    /// Why the last pick was refused, shown as a disabled first row until
    /// the text changes.
    pub refusal: Option<Refusal>,
    /// The local date when the picker opened, `YYYY-MM-DD`: New project's
    /// placeholder (playtest B6). Read once here so drawing stays pure.
    today: String,
}

impl ProjectPicker {
    /// A fresh picker, opened today (the fixed mock day in tests and UI
    /// captures, see [`crate::tools::wall_now`]).
    pub fn new(mode: Mode) -> Self {
        use crate::shell::stats_bar;
        Self::opened_on(
            mode,
            stats_bar::date(crate::tools::wall_now(), stats_bar::local_offset()),
        )
    }

    /// A fresh picker opened on the day `today` (`YYYY-MM-DD`).
    pub fn opened_on(mode: Mode, today: String) -> Self {
        Self {
            mode,
            query: LineInput::capped(MAX_QUERY_CHARS),
            selected: 0,
            checking: false,
            refusal: None,
            today,
        }
    }

    /// Muted text in the empty input line. For New project it is today's
    /// date: Enter on the empty line creates the project of that name (the
    /// row under it says so, and names `<date>-N` when the date is taken).
    pub fn placeholder(&self) -> &str {
        self.mode.placeholder().unwrap_or(&self.today)
    }

    /// The action that opens this picker (it also confirms the switch).
    pub fn action(&self) -> Action {
        match self.mode {
            Mode::New => Action::ProjectNew,
            Mode::Open => Action::ProjectOpen,
            Mode::Recent => Action::ProjectRecent,
            Mode::Startup => Action::ProjectOpen,
            Mode::SaveAs => Action::ProjectSaveAs,
        }
    }

    /// The pick is being checked: show `Checking…`.
    pub fn start_check(&mut self) {
        self.checking = true;
        if self.refusal.take().is_some() {
            // The refusal row above it is gone.
            self.selected = self.selected.saturating_sub(1);
        }
    }

    /// The pick was refused: shown inline, the text kept, the row picked
    /// before selected again (below the refusal row).
    pub fn refuse(&mut self, refusal: Refusal) {
        self.checking = false;
        self.refusal = Some(refusal);
        self.selected = self.selected.saturating_add(1);
    }

    /// The rows for `info` and the current text.
    pub fn rows(&self, info: &ProjectInfo) -> Vec<Row> {
        if self.checking {
            return vec![Row {
                label: "Checking…".into(),
                detail: String::new(),
                target: None,
                kind: RowKind::Plain,
            }];
        }
        let mut rows = match self.mode {
            Mode::New => vec![self.new_row(info)],
            Mode::Open => self.open_rows(info, false, true),
            Mode::Recent => self.open_rows(info, true, true),
            Mode::Startup => self.startup_rows(info),
            Mode::SaveAs => vec![self.save_as_row(info)],
        };
        if let Some(refusal) = &self.refusal {
            let create_below =
                matches!(refusal.why, ProjectRefusal::NotFound(_)) && rows.iter().any(creates);
            let (label, kind) = if create_below {
                (
                    refusal.copy_create_below(REFUSAL_CELLS).0,
                    RowKind::RefusalCreateBelow(refusal.clone()),
                )
            } else {
                (
                    refusal.copy(REFUSAL_CELLS).0,
                    RowKind::Refusal(refusal.clone()),
                )
            };
            rows.insert(
                0,
                Row {
                    label,
                    detail: String::new(),
                    target: None,
                    kind,
                },
            );
        }
        rows
    }

    /// After a refusal for a missing project: selects the `Create project
    /// …` row when there is one, so Enter does not pick the row that can
    /// only be refused again (CQ-8). Otherwise the selection stays.
    pub fn select_create(&mut self, info: &ProjectInfo) {
        if !matches!(
            self.refusal.as_ref().map(|r| &r.why),
            Some(ProjectRefusal::NotFound(_))
        ) {
            return;
        }
        if let Some(i) = self.rows(info).iter().position(creates) {
            self.selected = i;
        }
    }

    /// The name Enter on New project's empty line creates, with its
    /// folder: today's date, or the first free `<date>-2` … `<date>-99`
    /// when a project of that name is known or open (playtest B6). `None`
    /// without a data directory, or when all of them are taken.
    fn date_name(&self, info: &ProjectInfo) -> Option<(String, PathBuf)> {
        let root = info.root.as_ref()?;
        if !project::valid_name(&self.today) {
            return None;
        }
        let taken = |path: &Path| {
            info.dir.as_deref() == Some(path) || info.known.iter().any(|k| k.path == path)
        };
        std::iter::once(self.today.clone())
            .chain((2..=DATE_NAME_TRIES).map(|n| format!("{}-{n}", self.today)))
            .map(|name| {
                let path = root.join(&name);
                (name, path)
            })
            .find(|(_, path)| !taken(path))
    }

    fn new_row(&self, info: &ProjectInfo) -> Row {
        let q = self.query.trim();
        let disabled = |label: &str, detail: String| Row {
            label: label.to_owned(),
            detail,
            target: None,
            kind: RowKind::Plain,
        };
        if q.is_empty() {
            // Playtest B6 (the user's answer of 2026-12-13): Enter on the
            // empty line creates the project named by the date shown in
            // it. The row says so; a name already taken is never opened
            // or overwritten from here, the next free `<date>-N` is
            // offered instead and named in the row.
            let Some((name, path)) = self.date_name(info) else {
                return disabled(
                    "Type a project name",
                    "letters, digits, - _ . · or a path elsewhere".into(),
                );
            };
            let detail = if name == self.today {
                "Enter creates it · or type a name, or a path".to_owned()
            } else {
                format!("{} is taken · Enter creates this one", self.today)
            };
            return Row {
                label: format!("Create project {name}"),
                detail,
                kind: RowKind::Plain,
                target: Some(Target {
                    path,
                    mode: OpenMode::Create,
                    parent_made_on_open: true,
                    temporary: false,
                    label: name,
                }),
            };
        }
        match classify(q.as_ref()) {
            Choice::Path(p) => Row {
                label: format!("Create project in {}", p.display()),
                detail: String::new(),
                kind: RowKind::Plain,
                target: Some(Target {
                    label: p.display().to_string(),
                    path: p,
                    mode: OpenMode::Create,
                    parent_made_on_open: false,
                    temporary: false,
                }),
            },
            Choice::Name(n) => {
                let Some(root) = &info.root else {
                    return disabled("No data directory", "type a path instead".into());
                };
                if !project::valid_name(&n) {
                    return disabled(
                        "Not a valid name",
                        "letters, digits, - _ . (or a path with /)".into(),
                    );
                }
                let path = root.join(&n);
                if info.dir.as_deref() == Some(path.as_path()) {
                    return disabled(&n, "open now".into());
                }
                if let Some(k) = info.known.iter().find(|k| k.path == path) {
                    // Not a dead end: Enter opens it instead.
                    let name = if k.name.is_empty() { &n } else { &k.name };
                    return Row {
                        label: format!("Open {name}"),
                        detail: "exists already".into(),
                        kind: RowKind::Plain,
                        target: Some(Target {
                            path,
                            mode: OpenMode::Open,
                            parent_made_on_open: false,
                            temporary: false,
                            label: name.clone(),
                        }),
                    };
                }
                Row {
                    label: format!("Create project {n}"),
                    detail: path.display().to_string(),
                    kind: RowKind::PathDetail,
                    target: Some(Target {
                        path,
                        mode: OpenMode::Create,
                        parent_made_on_open: true,
                        temporary: false,
                        label: n,
                    }),
                }
            }
        }
    }

    /// The startup prompt's rows: with no text, Temporary first, then the
    /// projects, then the date-named new one; with text, a typed path (open,
    /// then create), the matching projects, a new name, then Temporary.
    fn startup_rows(&self, info: &ProjectInfo) -> Vec<Row> {
        let q = self.query.trim();
        let temporary = Row {
            label: "Temporary project".into(),
            detail: "deleted on quit unless saved".into(),
            kind: RowKind::Plain,
            target: info
                .root
                .as_deref()
                .and_then(Path::parent)
                .map(|data| Target {
                    path: project::temporary::temporary_root(data),
                    mode: OpenMode::Create,
                    parent_made_on_open: true,
                    label: project::temporary::TEMPORARY_NAME.into(),
                    temporary: true,
                }),
        };
        let mut rows = self.open_rows(info, false, false);
        if q.is_empty() {
            rows.insert(0, temporary);
            // QA-2917: the same row as New project's empty line (one
            // function, [`Self::new_row`]): Enter or a click on it creates
            // the project named by today's date. It was a disabled hint,
            // so the first "New project" a user met did nothing.
            rows.push(self.new_row(info));
            return rows;
        }
        let new = self.new_row(info);
        if let Some(t) = &new.target {
            // A typed path: Open first, then Create; a name: after the
            // projects that match it. An existing name is listed already.
            if t.mode == OpenMode::Create {
                rows.push(new);
            }
        } else {
            rows.push(new);
        }
        rows.push(temporary);
        rows
    }

    /// Save project as…: where the temporary project goes, or why not.
    fn save_as_row(&self, info: &ProjectInfo) -> Row {
        let disabled = |label: String, detail: &str| Row {
            label,
            detail: detail.to_owned(),
            target: None,
            kind: RowKind::Plain,
        };
        if !info.temporary {
            return disabled("Not a temporary project".into(), "it is saved as it goes");
        }
        let q = self.query.trim();
        if q.is_empty() {
            return disabled("Type a project name".into(), "letters, digits, - _ .");
        }
        let target = |path: PathBuf, parent_made_on_open, label: String| Target {
            path,
            mode: OpenMode::Create,
            parent_made_on_open,
            label,
            temporary: false,
        };
        match classify(q.as_ref()) {
            Choice::Path(p) => Row {
                label: format!("Save in {}", p.display()),
                detail: String::new(),
                kind: RowKind::Plain,
                target: Some(target(p.clone(), false, p.display().to_string())),
            },
            Choice::Name(n) => {
                let Some(root) = &info.root else {
                    return disabled("No data directory".into(), "type a path instead");
                };
                if !project::valid_name(&n) {
                    return disabled(
                        "Not a valid name".into(),
                        "letters, digits, - _ . (or a path with /)",
                    );
                }
                let path = root.join(&n);
                if info.known.iter().any(|k| k.path == path) {
                    return disabled(format!("{n} exists already"), "pick another name");
                }
                Row {
                    label: format!("Save as {n}"),
                    detail: path.display().to_string(),
                    kind: RowKind::PathDetail,
                    target: Some(target(path, true, n)),
                }
            }
        }
    }

    fn open_rows(&self, info: &ProjectInfo, recent_only: bool, fallback: bool) -> Vec<Row> {
        let q = self.query.trim();
        let mut rows = Vec::new();
        // A typed path opens that folder.
        if !recent_only {
            if let Choice::Path(p) = classify(q.as_ref()) {
                if !q.is_empty() {
                    rows.push(Row {
                        label: format!("Open {}", p.display()),
                        detail: String::new(),
                        kind: RowKind::Plain,
                        target: Some(Target {
                            label: p.display().to_string(),
                            path: p,
                            mode: OpenMode::Open,
                            parent_made_on_open: false,
                            temporary: false,
                        }),
                    });
                }
            }
        }
        let mut seen: Vec<&Path> = Vec::new();
        let mut candidates: Vec<(&str, &Path)> = Vec::new();
        for r in &info.recent {
            candidates.push((r.name.as_str(), r.path.as_path()));
        }
        if !recent_only {
            for k in &info.known {
                candidates.push((k.name.as_str(), k.path.as_path()));
            }
        }
        let mut scored: Vec<(i32, usize, Row)> = Vec::new();
        for (order, (name, path)) in candidates.into_iter().enumerate() {
            if seen.contains(&path) {
                continue;
            }
            seen.push(path);
            let shown = path.display().to_string();
            let name = if name.is_empty() { "project" } else { name };
            let score = fuzzy_match(q, &format!("{name} {shown}"));
            let Some((score, _)) = score else { continue };
            let current = info.dir.as_deref() == Some(path);
            let row = Row {
                label: name.to_owned(),
                detail: if current {
                    format!("{shown} · open now")
                } else {
                    shown
                },
                kind: RowKind::PathDetail,
                target: (!current).then(|| Target {
                    path: path.to_path_buf(),
                    mode: OpenMode::Open,
                    parent_made_on_open: false,
                    temporary: false,
                    label: name.to_owned(),
                }),
            };
            scored.push((score, order, row));
        }
        // Recent order with no query; best match first with one. The open
        // project (not pickable) goes last, so the first row can be picked.
        if !q.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        scored.sort_by_key(|(_, _, r)| r.target.is_none());
        rows.extend(scored.into_iter().map(|(_, _, r)| r));
        // Never a list of nothing pickable without a word on what to do
        // (the open project's own row stays below it).
        if fallback && rows.iter().all(|r| r.target.is_none()) {
            let (label, detail) = if q.is_empty() {
                ("No other projects yet", "New project… creates one")
            } else if recent_only {
                ("No matching projects", "Esc, then Open project… for paths")
            } else {
                ("No matching projects", "a path with / opens a folder")
            };
            rows.insert(
                0,
                Row {
                    label: label.into(),
                    detail: detail.into(),
                    target: None,
                    kind: RowKind::Plain,
                },
            );
        }
        rows
    }

    fn move_by(&mut self, delta: isize, n: usize) {
        if n == 0 {
            self.selected = 0;
            return;
        }
        let cur = isize::try_from(self.selected.min(n - 1)).unwrap_or(0);
        let max = isize::try_from(n - 1).unwrap_or(0);
        self.selected = usize::try_from((cur + delta).clamp(0, max)).unwrap_or(0);
    }

    #[cfg(test)]
    fn set_query(&mut self, q: String) {
        self.query.clear();
        self.query.insert(&q);
        self.edited();
    }

    /// The name line changed: the list starts at its top again and an old
    /// refusal no longer describes it.
    fn edited(&mut self) {
        self.selected = 0;
        self.refusal = None;
    }

    fn push_text(&mut self, text: &str) {
        self.query.insert(text);
        self.edited();
    }

    /// An editing key for the name line (the shared one-line input, E8).
    fn edit_key(&mut self, chord: &crate::keymap::KeyChord) {
        if self.query.key(chord) == Some(true) {
            self.edited();
        }
    }

    fn pick(&self, rows: &[Row], i: usize) -> Outcome {
        match rows.get(i).and_then(|r| r.target.clone()) {
            Some(t) => Outcome::Pick(t),
            None => Outcome::Open,
        }
    }

    /// Handles an action while open (it traps everything).
    pub fn handle(&mut self, action: &Action, info: &ProjectInfo, scroll_lines: u16) -> Outcome {
        if self.checking {
            // Only leaving works while the pick is checked.
            return match action {
                Action::Cancel => Outcome::Close,
                Action::Quit => Outcome::Quit,
                Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                    if at.target == Some(HitTarget::Backdrop) =>
                {
                    Outcome::Close
                }
                _ => Outcome::Open,
            };
        }
        let rows = self.rows(info);
        let n = rows.len();
        let wheel = isize::try_from(scroll_lines).unwrap_or(1).max(1);
        let page = isize::try_from(PAGE).unwrap_or(1);
        match action {
            Action::Cancel | Action::CommandPalette => return Outcome::Close,
            Action::Quit => return Outcome::Quit,
            Action::Confirm => return self.pick(&rows, self.selected),
            Action::ScrollUp | Action::FocusPrev => self.move_by(-1, n),
            Action::ScrollDown | Action::FocusNext => self.move_by(1, n),
            Action::PageUp => self.move_by(-page, n),
            Action::PageDown => self.move_by(page, n),
            Action::Paste(text) => self.push_text(text),
            Action::SelectAll => self.query.select_all(),
            Action::Key(chord) => match chord.key {
                // Home and End move in the list (the name line has Ctrl+A,
                // Ctrl+E and the arrows).
                Key::Home if chord.mods == Mods::NONE => self.selected = 0,
                Key::End if chord.mods == Mods::NONE => self.move_by(isize::MAX / 2, n),
                _ => self.edit_key(chord),
            },
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match at.target {
                    // As in the palette (UX-01-11): a press on a row leaves
                    // the selection, and so the page, alone; its release
                    // picks that row (`ActivateRow`). Selecting on the press
                    // scrolled the list under the pointer, so the release
                    // missed the row and the click was lost (QA-MENU-1).
                    Some(HitTarget::PaletteRow(_)) => {}
                    Some(HitTarget::Backdrop) => return Outcome::Close,
                    _ => {}
                }
            }
            Action::ActivateRow(i) => {
                let out = self.pick(&rows, *i);
                // A row that cannot be picked does nothing at all.
                if matches!(out, Outcome::Pick(_)) {
                    self.selected = *i;
                }
                return out;
            }
            // A3: as in the palette, the bar moves the selection to the
            // last row of the page asked for.
            Action::ScrollTo { offset, view, .. } => {
                self.selected = offset
                    .saturating_add(view.saturating_sub(1))
                    .min(n.saturating_sub(1));
            }
            Action::Scroll { at, dir } => {
                if matches!(
                    at.target,
                    Some(HitTarget::PaletteRow(_) | HitTarget::Overlay)
                ) {
                    match dir {
                        ScrollDir::Up => self.move_by(-wheel, n),
                        ScrollDir::Down => self.move_by(wheel, n),
                        ScrollDir::Left | ScrollDir::Right => {}
                    }
                }
            }
            _ => {}
        }
        Outcome::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;
    use crate::project::KnownProject;
    use hexe_core::project::RecentProject;

    fn info() -> ProjectInfo {
        let p = |s: &str| PathBuf::from(format!("/d/projects/{s}"));
        ProjectInfo {
            name: "default".into(),
            dir: Some(p("default")),
            id: None,
            root: Some(PathBuf::from("/d/projects")),
            recent: vec![
                RecentProject {
                    path: p("default"),
                    name: "default".into(),
                    opened: 2,
                },
                RecentProject {
                    path: PathBuf::from("/work/engagement"),
                    name: "engagement".into(),
                    opened: 1,
                },
            ],
            known: vec![
                KnownProject {
                    path: p("acme"),
                    name: "acme".into(),
                },
                KnownProject {
                    path: p("default"),
                    name: "default".into(),
                },
            ],
            notes: Vec::new(),
            temporary: false,
            left: None,
        }
    }

    fn typed(p: &mut ProjectPicker, s: &str, info: &ProjectInfo) {
        for c in s.chars() {
            p.handle(
                &Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))),
                info,
                3,
            );
        }
    }

    #[test]
    fn recent_lists_newest_first_and_disables_the_open_one() {
        let i = info();
        let p = ProjectPicker::new(Mode::Recent);
        let rows = p.rows(&i);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "engagement");
        assert_eq!(rows[1].label, "default");
        assert!(rows[1].target.is_none());
        assert!(rows[1].detail.ends_with("open now"));
        // Enter on the open one does nothing.
        let mut p = p;
        p.handle(&Action::ScrollDown, &i, 3);
        assert_eq!(p.handle(&Action::Confirm, &i, 3), Outcome::Open);
        p.handle(&Action::ScrollUp, &i, 3);
        assert!(matches!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(Target { mode: OpenMode::Open, ref path, .. }) if path == Path::new("/work/engagement")
        ));
    }

    #[test]
    fn open_merges_known_and_recent_and_filters() {
        let i = info();
        let mut p = ProjectPicker::new(Mode::Open);
        let labels: Vec<String> = p.rows(&i).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["engagement", "acme", "default"]);
        typed(&mut p, "acm", &i);
        let rows = p.rows(&i);
        assert_eq!(rows[0].label, "acme");
        p.set_query("./elsewhere".into());
        let rows = p.rows(&i);
        assert_eq!(rows[0].label, "Open ./elsewhere");
    }

    #[test]
    fn new_validates_the_name() {
        let i = info();
        let mut p = ProjectPicker::new(Mode::New);
        // Playtest B6: the empty line creates the date-named project.
        assert_eq!(
            p.rows(&i)[0].target.as_ref().map(|t| t.mode),
            Some(OpenMode::Create)
        );
        typed(&mut p, "acme", &i);
        // UX V0 request 7: a taken name opens it instead of dead-ending.
        let row = &p.rows(&i)[0];
        assert_eq!(
            (row.label.as_str(), row.detail.as_str()),
            ("Open acme", "exists already")
        );
        assert_eq!(
            row.target.as_ref().map(|t| (t.path.clone(), t.mode)),
            Some((PathBuf::from("/d/projects/acme"), OpenMode::Open))
        );
        // The open project's own name is not a target.
        p.set_query("default".into());
        assert!(p.rows(&i)[0].target.is_none());
        p.set_query("a b".into());
        assert_eq!(p.rows(&i)[0].label, "Not a valid name");
        p.set_query("beta".into());
        let row = &p.rows(&i)[0];
        assert_eq!(row.label, "Create project beta");
        assert_eq!(
            row.target
                .as_ref()
                .map(|t| (t.path.clone(), t.mode, t.parent_made_on_open)),
            Some((PathBuf::from("/d/projects/beta"), OpenMode::Create, true))
        );
        p.set_query("/tmp/x".into());
        assert_eq!(
            p.rows(&i)[0].target.as_ref().map(|t| t.parent_made_on_open),
            Some(false)
        );
    }

    fn app() -> crate::app::AppState {
        let mut s = match crate::keymap::Keymap::defaults() {
            Ok(k) => crate::app::AppState::new(k),
            Err(e) => panic!("{e}"),
        };
        s.project = info();
        s
    }

    fn draw(state: &crate::app::AppState, w: u16, h: u16) -> (String, crate::hit::HitMap) {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let mut hits = crate::hit::HitMap::new();
        if let Err(e) = term.draw(|f| hits = crate::ui::render(state, f)) {
            panic!("{e}");
        }
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        (out, hits)
    }

    fn picker(s: &crate::app::AppState) -> Option<&ProjectPicker> {
        match &s.overlay {
            Some(crate::app::Overlay::Projects(p)) => Some(p),
            _ => None,
        }
    }

    #[test]
    fn palette_actions_open_the_pickers() {
        let mut s = app();
        for (action, mode) in [
            (Action::ProjectNew, Mode::New),
            (Action::ProjectOpen, Mode::Open),
            (Action::ProjectRecent, Mode::Recent),
        ] {
            s.apply(action);
            assert_eq!(picker(&s).map(|p| p.mode), Some(mode));
            assert_eq!(s.chain(), [crate::keymap::Context::Palette]);
            s.apply(Action::Cancel);
            assert!(s.overlay.is_none());
        }
    }

    #[test]
    fn picking_before_the_engine_runs_says_so() {
        let mut s = app();
        s.apply(Action::ProjectRecent);
        s.apply(Action::Confirm);
        assert!(s.overlay.is_none());
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert!(toast.contains("Still starting"), "{toast}");
    }

    #[test]
    fn a_checked_project_asks_then_switches() {
        let mut s = app();
        s.expect_project_check(7, "engagement");
        // A stale answer is ignored.
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 6,
            result: Ok(PathBuf::from("/x")),
        });
        assert!(s.overlay.is_none());
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 7,
            result: Ok(PathBuf::from("/work/engagement")),
        });
        let Some(crate::app::Overlay::Dialog(d)) = &s.overlay else {
            panic!("no dialog");
        };
        assert_eq!(d.purpose, crate::dialog::Purpose::SwitchProject);
        assert!(d.message[0].contains("engagement"));
        let (screen, _) = draw(&s, 80, 24);
        assert!(screen.contains("Switch project?"), "{screen}");
        s.apply(Action::Confirm);
        assert!(s.should_quit);
        assert_eq!(s.switch_to, Some(PathBuf::from("/work/engagement")));
    }

    #[test]
    fn cancelling_the_switch_forgets_it() {
        let mut s = app();
        s.expect_project_check(1, "engagement");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 1,
            result: Ok(PathBuf::from("/work/engagement")),
        });
        s.apply(Action::Cancel);
        assert!(s.overlay.is_none());
        assert!(!s.should_quit);
        // A later quit is a plain quit.
        s.apply(Action::Quit);
        s.apply(Action::Confirm);
        assert!(s.should_quit);
        assert_eq!(s.switch_to, None);
    }

    #[test]
    fn a_refused_or_current_project_is_toasted() {
        let mut s = app();
        s.expect_project_check(2, "x");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 2,
            result: Err(crate::engine::ProjectRefusal::NotAProject(PathBuf::from(
                "/x\u{1b}[2J",
            ))),
        });
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert_eq!(toast, "/x·[2J is not a hexe project");
        assert!(s.overlay.is_none());
        s.expect_project_check(3, "default");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 3,
            result: Ok(PathBuf::from("/d/projects/default")),
        });
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert_eq!(toast, "default is open already");
        assert!(s.overlay.is_none());
    }

    #[test]
    fn picker_renders_like_the_palette() {
        let mut s = app();
        s.apply(Action::ProjectOpen);
        let (screen, hits) = draw(&s, 80, 24);
        insta::assert_snapshot!("project_picker_open_80x24", screen);
        // Rows are palette rows: a release on one picks it.
        let rows = (0..24u16)
            .flat_map(|y| (0..80u16).map(move |x| (x, y)))
            .filter_map(|(x, y)| match hits.hit(x, y) {
                Some(HitTarget::PaletteRow(i)) => Some(*i),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(rows.into_iter().collect::<Vec<_>>(), [0, 1, 2]);
        s.apply(Action::Cancel);
        s.apply(Action::ProjectNew);
        typed_app(&mut s, "beta");
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("project_picker_new_80x24", screen);
    }

    fn typed_app(s: &mut crate::app::AppState, text: &str) {
        for c in text.chars() {
            s.apply(Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))));
        }
    }

    fn alone() -> ProjectInfo {
        let mut i = info();
        let dir = i.dir.clone();
        i.recent.retain(|r| dir.as_ref() == Some(&r.path));
        i.known.retain(|k| dir.as_ref() == Some(&k.path));
        i
    }

    /// UX V0 request 4: empty and no-match states say what to do.
    #[test]
    fn empty_and_no_match_rows_say_what_to_do() {
        let i = alone();
        for mode in [Mode::Recent, Mode::Open] {
            let rows = ProjectPicker::new(mode).rows(&i);
            assert_eq!(rows[0].label, "No other projects yet");
            assert_eq!(rows[0].detail, "New project… creates one");
            assert!(rows[0].target.is_none());
            // The open project's row stays below it.
            assert_eq!(rows[1].label, "default");
        }
        let i = info();
        let mut p = ProjectPicker::new(Mode::Recent);
        typed(&mut p, "zzz", &i);
        let rows = p.rows(&i);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].detail.as_str()),
            ("No matching projects", "Esc, then Open project… for paths")
        );
        let mut p = ProjectPicker::new(Mode::Open);
        typed(&mut p, "zzz", &i);
        let rows = p.rows(&i);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].detail.as_str()),
            ("No matching projects", "a path with / opens a folder")
        );
    }

    /// UX V0 request 8: the picker waits for the check, then shows a
    /// refusal inline and keeps the text.
    #[test]
    fn a_pick_is_checked_in_the_picker_and_a_refusal_stays_inline() {
        let i = info();
        let mut p = ProjectPicker::new(Mode::Open);
        typed(&mut p, "./nope", &i);
        p.start_check();
        assert_eq!(p.rows(&i).len(), 1);
        assert_eq!(p.rows(&i)[0].label, "Checking…");
        // Typing and Enter are ignored meanwhile; Esc leaves.
        typed(&mut p, "x", &i);
        assert_eq!(p.handle(&Action::Confirm, &i, 3), Outcome::Open);
        assert_eq!(p.query, "./nope");
        p.refuse(Refusal {
            why: ProjectRefusal::NotFound(PathBuf::from("./nope")),
            label: "./nope".into(),
        });
        let rows = p.rows(&i);
        // The toast form; drawn, the row gets its full width (UX V0-3).
        assert_eq!(
            rows[0].label,
            "No project at …ope · New project… creates it"
        );
        assert!(rows[0].target.is_none());
        assert_eq!(rows[1].label, "Open ./nope");
        assert_eq!(p.selected, 1, "the refused row is selected again");
        // Picking it again drops the refusal row first.
        assert!(matches!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(_)
        ));
        p.start_check();
        p.refuse(Refusal {
            why: ProjectRefusal::TooNew,
            label: "again".into(),
        });
        assert_eq!(p.selected, 1);
        // Editing the text clears the refusal.
        typed(&mut p, "r", &i);
        assert_eq!(p.query, "./noper");
        assert_eq!(p.rows(&i)[0].label, "Open ./noper");
        let mut p = ProjectPicker::new(Mode::Open);
        p.start_check();
        assert_eq!(p.handle(&Action::Cancel, &i, 3), Outcome::Close);
    }

    #[test]
    fn a_refusal_while_the_picker_waits_is_shown_in_it() {
        let mut s = app();
        s.apply(Action::ProjectOpen);
        if let Some(crate::app::Overlay::Projects(p)) = &mut s.overlay {
            p.start_check();
        }
        s.expect_project_check(4, "acme");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 4,
            result: Err(crate::engine::ProjectRefusal::Locked(Some(9))),
        });
        assert!(s.toast.is_none(), "no toast while the picker shows it");
        let rows = picker(&s).map(|p| p.rows(&s.project)).unwrap_or_default();
        assert_eq!(rows[0].label, "acme is open in another hexe · pid 9");
        // Success closes the picker and asks.
        s.expect_project_check(5, "acme");
        if let Some(crate::app::Overlay::Projects(p)) = &mut s.overlay {
            p.start_check();
        }
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 5,
            result: Ok(PathBuf::from("/d/projects/acme")),
        });
        assert!(matches!(s.overlay, Some(crate::app::Overlay::Dialog(_))));
    }

    /// QA-69 / UX V0-3: a refusal in the picker uses the row's width: the
    /// pid is never cut, paths are cut from the left only when the row is
    /// too narrow. Toasts keep 44 cells.
    #[test]
    fn refusals_use_the_width_they_get() {
        let lock = |label: &str| Refusal {
            why: ProjectRefusal::Locked(Some(4_294_967_295)),
            label: label.into(),
        };
        // QA-69's case: a five-digit pid used to lose its last digit.
        let (t, _) = Refusal {
            why: ProjectRefusal::Locked(Some(25813)),
            label: "locked1".into(),
        }
        .copy(REFUSAL_CELLS);
        assert_eq!(t, "locked1 is open in another hexe · pid 25813");
        let (t, _) = lock("locked1").copy(REFUSAL_CELLS);
        assert_eq!(t, "lo… is open in another hexe · pid 4294967295");
        let (t, _) = lock(&"x".repeat(40)).copy(REFUSAL_CELLS);
        assert!(
            t.ends_with("… is open in another hexe · pid 4294967295"),
            "{t}"
        );
        assert!(crate::ui::width(&t) <= 44, "{t}");
        let (t, _) = lock(&"x".repeat(40)).copy(100);
        assert_eq!(
            t,
            format!(
                "{} is open in another hexe · pid 4294967295",
                "x".repeat(40)
            )
        );
        let long = PathBuf::from("/home/user/HEXE/.claude/worktrees/missing/projects/list");
        let missing = Refusal {
            why: ProjectRefusal::NotFound(long.clone()),
            label: "list".into(),
        };
        let (t, _) = missing.copy(120);
        assert_eq!(
            t,
            format!("No project at {} · New project… creates it", long.display())
        );
        let (t, _) = missing.copy(60);
        assert!(t.starts_with("No project at …"), "{t}");
        assert!(t.contains("projects/list · New project… creates it"), "{t}");
        assert_eq!(crate::ui::width(&t), 60, "{t}");
        let (t, _) = missing.copy(REFUSAL_CELLS);
        assert_eq!(t, "No project at …ist · New project… creates it");
    }

    /// QA-69: list rows cut their paths from the left, so the tail that
    /// tells them apart shows.
    #[test]
    fn list_paths_are_cut_from_the_left() {
        let mut s = app();
        s.project.known.push(KnownProject {
            path: PathBuf::from(
                "/home/someone/engagements/2026/client-with-a-very-long-name/projects/acme-web",
            ),
            name: "web".into(),
        });
        s.apply(Action::ProjectOpen);
        let (screen, _) = draw(&s, 80, 24);
        let line = screen
            .lines()
            .find(|l| l.contains(" web "))
            .unwrap_or_default();
        assert!(line.contains("…"), "{line}");
        assert!(line.contains("projects/acme-web"), "{line}");
    }

    /// UX V0-2: `Checking…` and an inline refusal at 80×24; the refusal
    /// label is drawn in `warn` for a locked project, `danger` otherwise.
    #[test]
    fn checking_and_refusal_snapshots() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let fg_of = |s: &crate::app::AppState, needle: &str| {
            let mut term = match Terminal::new(TestBackend::new(80, 24)) {
                Ok(t) => t,
                Err(e) => panic!("{e}"),
            };
            if let Err(e) = term.draw(|f| {
                crate::ui::render(s, f);
            }) {
                panic!("{e}");
            }
            let buf = term.backend().buffer().clone();
            for y in 0..buf.area.height {
                let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
                if let Some(b) = row.find(needle) {
                    let x = u16::try_from(row[..b].chars().count()).unwrap_or(0);
                    return buf[(x, y)].fg;
                }
            }
            panic!("{needle} not drawn");
        };
        let mut s = app();
        s.apply(Action::ProjectOpen);
        if let Some(crate::app::Overlay::Projects(p)) = &mut s.overlay {
            p.query = "acme".into();
            p.start_check();
        }
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("picker_checking_80x24", screen);
        assert!(screen.contains("Checking…"), "{screen}");
        if let Some(crate::app::Overlay::Projects(p)) = &mut s.overlay {
            p.refuse(Refusal {
                why: ProjectRefusal::Locked(Some(25813)),
                label: "acme".into(),
            });
        }
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("picker_refusal_locked_80x24", screen);
        assert!(
            screen.contains("acme is open in another hexe · pid 25813"),
            "{screen}"
        );
        assert_eq!(fg_of(&s, "acme is open"), s.theme.warn);
        if let Some(crate::app::Overlay::Projects(p)) = &mut s.overlay {
            p.start_check();
            p.refuse(Refusal {
                why: ProjectRefusal::NotAProject(PathBuf::from(
                    "/home/someone/engagements/2026/client-with-a-long-name/acme",
                )),
                label: "acme".into(),
            });
        }
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("picker_refusal_not_a_project_80x24", screen);
        // V0 review #19: a 1-cell gutter before the right border.
        assert!(screen.contains("is not a hexe project ┃"), "{screen}");
        assert!(
            screen.contains("long-name/acme is not a hexe project"),
            "{screen}"
        );
        assert_eq!(fg_of(&s, "is not a hexe"), s.theme.danger);
    }

    /// UX V0 request 11: the key text never runs into a long name.
    #[test]
    fn the_bottom_border_drops_the_keys_when_the_name_is_long() {
        let mut s = app();
        s.project.name = "n".repeat(32);
        s.apply(Action::ProjectOpen);
        let (screen, _) = draw(&s, 60, 20);
        let border = |screen: &str| {
            screen
                .lines()
                .find(|l| l.contains("now: "))
                .unwrap_or_default()
                .to_owned()
        };
        let line = border(&screen);
        assert!(line.contains(&"n".repeat(32)), "{screen}");
        assert!(!line.contains("Esc close"), "{screen}");
        let (wide, _) = draw(&s, 100, 20);
        assert!(border(&wide).contains("Enter pick · Esc close"), "{wide}");
    }

    #[test]
    fn rows_click_and_activate() {
        let i = info();
        let mut p = ProjectPicker::new(Mode::Recent);
        assert!(matches!(
            p.handle(&Action::ActivateRow(0), &i, 3),
            Outcome::Pick(_)
        ));
        assert_eq!(p.handle(&Action::ActivateRow(1), &i, 3), Outcome::Open);
        assert_eq!(p.selected, 0, "a row that cannot be picked moves nothing");
        assert_eq!(p.handle(&Action::ActivateRow(9), &i, 3), Outcome::Open);
        assert_eq!(p.handle(&Action::Cancel, &i, 3), Outcome::Close);
        assert_eq!(p.handle(&Action::Quit, &i, 3), Outcome::Quit);
    }

    /// QA-MENU-1: in a scrolled list a click on a row picks that row at
    /// once. The press selected the row, which scrolled the list under the
    /// pointer: the release met another row and the click was lost.
    #[test]
    fn a_click_in_a_scrolled_list_picks_the_row_that_was_pressed() {
        let mut state = app();
        state.project.known = (0..40)
            .map(|n| KnownProject {
                path: PathBuf::from(format!("/d/projects/p{n:02}")),
                name: format!("p{n:02}"),
            })
            .collect();
        let mut app = crate::testkit::App::with_state(state, 80, 24);
        app.act(Action::ProjectOpen).keys("end");
        let rows: Vec<(usize, ratatui::layout::Rect)> = app
            .hits()
            .regions()
            .iter()
            .filter_map(|(r, t)| match t {
                HitTarget::PaletteRow(i) => Some((*i, *r)),
                _ => None,
            })
            .collect();
        assert!(rows[0].0 > 0, "the list is scrolled\n{}", app.screen());
        let (i, r) = rows[rows.len() / 2];
        app.press(r.x + 2, r.y);
        assert_eq!(
            app.hits().hit(r.x + 2, r.y),
            Some(&HitTarget::PaletteRow(i)),
            "the press moved the list\n{}",
            app.screen()
        );
        app.release(r.x + 2, r.y);
        // Picked: without an engine the app says so and closes the picker.
        assert!(picker(&app.state).is_none(), "{}", app.screen());
        assert!(app.toast().contains("Still starting"), "{}", app.toast());
    }

    /// Playtest B6: New project's placeholder is the day the picker opened,
    /// `YYYY-MM-DD`, and Enter on the empty line creates the project of
    /// that name (the user's answer of 2026-12-13). The row under the line
    /// says what Enter does; a click on it does the same. The date is
    /// never typed into the line. The other pickers keep their words.
    #[test]
    fn enter_on_the_empty_new_project_line_creates_the_date_named_project() {
        let i = info();
        let mut p = ProjectPicker::opened_on(Mode::New, "2026-12-12".into());
        assert_eq!(p.placeholder(), "2026-12-12");
        let rows = p.rows(&i);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Create project 2026-12-12");
        assert!(
            rows[0].detail.starts_with("Enter creates it"),
            "{:?}",
            rows[0]
        );
        assert!(rows[0].detail.contains("or a path"), "{}", rows[0].detail);
        let want = Target {
            path: PathBuf::from("/d/projects/2026-12-12"),
            mode: OpenMode::Create,
            parent_made_on_open: true,
            label: "2026-12-12".into(),
            temporary: false,
        };
        assert_eq!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(want.clone())
        );
        assert!(p.query.is_empty(), "the date is never typed for the user");
        // The mouse: the row is the button.
        assert_eq!(
            p.handle(&Action::ActivateRow(0), &i, 3),
            Outcome::Pick(want)
        );
        // Typed, the date is a name like any other.
        typed(&mut p, "2026-12-12", &i);
        assert!(matches!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(Target { mode: OpenMode::Create, ref label, .. }) if label == "2026-12-12"
        ));
        // The test clock is the mock day; the date is fixed in captures too.
        assert_eq!(ProjectPicker::new(Mode::New).placeholder(), "2026-11-18");
        for (mode, words) in [
            (Mode::Open, "Type to filter, or a path"),
            (Mode::Recent, "Type to filter"),
            (Mode::Startup, "Type to filter, a new name, or a path"),
            (
                Mode::SaveAs,
                "Type a name, or a path for a folder elsewhere",
            ),
        ] {
            assert_eq!(ProjectPicker::new(mode).placeholder(), words);
        }
    }

    /// Playtest B6: a date name already taken is never opened or
    /// overwritten from the empty line; the next free `<date>-N` is
    /// offered and the row names both.
    #[test]
    fn a_taken_date_name_offers_the_next_free_suffix() {
        let known = |n: &str| KnownProject {
            path: PathBuf::from(format!("/d/projects/{n}")),
            name: n.into(),
        };
        let mut i = info();
        i.known.push(known("2026-12-12"));
        let mut p = ProjectPicker::opened_on(Mode::New, "2026-12-12".into());
        let rows = p.rows(&i);
        assert_eq!(rows[0].label, "Create project 2026-12-12-2");
        assert_eq!(
            rows[0].detail,
            "2026-12-12 is taken · Enter creates this one"
        );
        assert!(matches!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(Target { mode: OpenMode::Create, ref path, .. })
                if path == Path::new("/d/projects/2026-12-12-2")
        ));
        // `-2` taken as well, and the open project counts as taken.
        i.known.push(known("2026-12-12-2"));
        i.dir = Some(PathBuf::from("/d/projects/2026-12-12-3"));
        assert_eq!(p.rows(&i)[0].label, "Create project 2026-12-12-4");
        // The typed name keeps the dialog's own collision row.
        typed(&mut p, "2026-12-12", &i);
        assert_eq!(p.rows(&i)[0].label, "Open 2026-12-12");
        // No data directory: nothing to create by name.
        i.root = None;
        let mut p = ProjectPicker::opened_on(Mode::New, "2026-12-12".into());
        assert_eq!(p.rows(&i)[0].label, "Type a project name");
        assert_eq!(p.handle(&Action::Confirm, &i, 3), Outcome::Open);
    }

    /// The startup prompt's view: nothing open yet.
    fn startup_info() -> ProjectInfo {
        let mut i = info();
        i.name.clear();
        i.dir = None;
        i
    }

    #[test]
    fn startup_offers_temporary_projects_and_a_new_one() {
        let i = startup_info();
        let mut p = ProjectPicker::new(Mode::Startup);
        let rows = p.rows(&i);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Temporary project",
                "default",
                "engagement",
                "acme",
                "Create project 2026-11-18"
            ]
        );
        let temp = rows[0].target.clone();
        assert!(temp.as_ref().is_some_and(|t| t.temporary));
        assert_eq!(temp.map(|t| t.path), Some(PathBuf::from("/d/temporary")));
        // Nothing is "open now": every project can be picked.
        assert!(rows[1..4].iter().all(|r| r.target.is_some()));
        // QA-2917: the last row is New project's empty-line row.
        assert_eq!(
            rows[4],
            ProjectPicker::new(Mode::New).rows(&i)[0],
            "one function for every entry point"
        );
        assert!(matches!(
            p.handle(&Action::Confirm, &i, 3),
            Outcome::Pick(Target {
                temporary: true,
                ..
            })
        ));
        // A new name: the matching projects first, then Create, then
        // Temporary.
        typed(&mut p, "acm", &i);
        let labels: Vec<String> = p.rows(&i).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["acme", "Create project acm", "Temporary project"]);
        // An existing name is listed once.
        p.set_query("acme".into());
        let labels: Vec<String> = p.rows(&i).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["acme", "Temporary project"]);
        // A path: open it, or create a project there.
        p.set_query("./eng".into());
        let rows = p.rows(&i);
        assert_eq!(rows[0].label, "Open ./eng");
        assert_eq!(
            rows[0].target.as_ref().map(|t| t.mode),
            Some(OpenMode::Open)
        );
        assert_eq!(rows[1].label, "Create project in ./eng");
        assert_eq!(
            rows[1].target.as_ref().map(|t| t.mode),
            Some(OpenMode::Create)
        );
        // A bad name says why, and Temporary is still there.
        p.set_query("a b".into());
        let labels: Vec<String> = p.rows(&i).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["Not a valid name", "Temporary project"]);
        // No data directory: no Temporary target.
        let mut none = startup_info();
        none.root = None;
        let rows = ProjectPicker::new(Mode::Startup).rows(&none);
        assert!(rows[0].target.is_none());
    }

    #[test]
    fn save_as_names_a_free_place_for_a_temporary_project() {
        let mut i = info();
        let mut p = ProjectPicker::new(Mode::SaveAs);
        // Not temporary: nothing to save.
        typed(&mut p, "beta", &i);
        assert_eq!(p.rows(&i)[0].label, "Not a temporary project");
        assert!(p.rows(&i)[0].target.is_none());
        i.temporary = true;
        let row = &p.rows(&i)[0];
        assert_eq!(row.label, "Save as beta");
        assert_eq!(
            row.target.as_ref().map(|t| (
                t.path.clone(),
                t.mode,
                t.parent_made_on_open,
                t.temporary
            )),
            Some((
                PathBuf::from("/d/projects/beta"),
                OpenMode::Create,
                true,
                false
            ))
        );
        // Taken names and bad names are refused before any check.
        p.set_query("acme".into());
        assert_eq!(p.rows(&i)[0].label, "acme exists already");
        assert!(p.rows(&i)[0].target.is_none());
        p.set_query("a b".into());
        assert_eq!(p.rows(&i)[0].label, "Not a valid name");
        p.set_query(String::new());
        assert_eq!(p.rows(&i)[0].label, "Type a project name");
        p.set_query("~/eng/acme".into());
        let row = &p.rows(&i)[0];
        assert!(row.label.starts_with("Save in "), "{}", row.label);
        assert_eq!(
            row.target.as_ref().map(|t| t.parent_made_on_open),
            Some(false)
        );
        assert_eq!(p.action(), Action::ProjectSaveAs);
    }

    fn temporary_app() -> crate::app::AppState {
        let mut s = app();
        s.project.name = "temporary".into();
        s.project.dir = Some(PathBuf::from("/d/temporary/20261108-120000-abcd0123"));
        s.project.temporary = true;
        s
    }

    #[test]
    fn save_as_opens_only_for_a_temporary_project() {
        let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut s = app();
        s.project.dir = Some(folder.path().to_path_buf());
        s.apply(Action::ProjectSaveAs);
        assert!(s.overlay.is_none());
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert_eq!(toast, "default is saved as it goes");
        assert!(!s.project_gone);

        // QA-CQ4-T1: the folder is gone (found now, or known from a failed
        // write): never "saved as it goes", and the tools are told.
        let missing = folder.path().join("deleted");
        let mut s = app();
        s.project.dir = Some(missing);
        s.apply(Action::ProjectSaveAs);
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert_eq!(toast, crate::app::PROJECT_GONE_SAVE_AS);
        assert!(!toast.contains("saved as it goes"));
        assert!(s.project_gone);
        let mut s = app();
        s.project.dir = Some(folder.path().to_path_buf());
        s.handle_notice(crate::engine::notice::EngineNotice::ProjectGone(
            "Project folder gone (moved?) · scope and tabs are not saved · /p".into(),
        ));
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert!(toast.starts_with("Project folder gone"), "{toast}");
        s.apply(Action::ProjectSaveAs);
        let toast = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
        assert_eq!(toast, crate::app::PROJECT_GONE_SAVE_AS);

        let mut s = temporary_app();
        s.apply(Action::ProjectSaveAs);
        assert!(matches!(
            &s.overlay,
            Some(crate::app::Overlay::Projects(p)) if p.mode == Mode::SaveAs
        ));
        typed_app(&mut s, "acme2");
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("project_picker_save_as_80x24", screen);
    }

    #[test]
    fn a_temporary_start_says_how_to_keep_it() {
        assert!(crate::ui::width(crate::app::TEMPORARY_HINT) <= 44);
        let mut s = app();
        let info = temporary_app().project;
        s.start_project(info, false);
        // UX-03-01 #3: a muted start-up note, not a toast.
        let note = s
            .start_note
            .as_ref()
            .map(|(t, _)| t.clone())
            .unwrap_or_default();
        assert_eq!(note, crate::app::TEMPORARY_HINT);
    }

    #[test]
    fn quitting_a_temporary_project_says_it_is_deleted() {
        let mut s = temporary_app();
        assert_eq!(s.held()[0], crate::app::TEMPORARY_LOST);
        s.apply(Action::Quit);
        let Some(crate::app::Overlay::Dialog(d)) = &s.overlay else {
            panic!("no dialog");
        };
        assert!(d.destructive);
        assert!(d.message.iter().any(|m| m == crate::app::TEMPORARY_LOST));
        // A switch away deletes it too, and says so.
        s.overlay = None;
        s.expect_project_check(4, "engagement");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 4,
            result: Ok(PathBuf::from("/work/engagement")),
        });
        let Some(crate::app::Overlay::Dialog(d)) = &s.overlay else {
            panic!("no dialog");
        };
        assert!(d.message.iter().any(|m| m == crate::app::TEMPORARY_LOST));
        assert!(d.destructive);
    }

    #[test]
    fn a_checked_save_asks_then_saves() {
        let mut s = temporary_app();
        s.expect_save_check(8, "acme2");
        s.handle_notice(crate::engine::EngineNotice::ProjectChecked {
            request: 8,
            result: Ok(PathBuf::from("/d/projects/acme2")),
        });
        let Some(crate::app::Overlay::Dialog(d)) = &s.overlay else {
            panic!("no dialog");
        };
        assert_eq!(d.title, "Save project as?");
        // Saving keeps the temporary project: no deletion line.
        assert!(!d.message.iter().any(|m| m == crate::app::TEMPORARY_LOST));
        assert!(!d.destructive);
        assert_eq!(d.keys, "Enter saves · Esc stays");
        let (screen, _) = draw(&s, 80, 24);
        insta::assert_snapshot!("save_as_dialog_80x24", screen);
        s.apply(Action::Confirm);
        assert!(s.should_quit);
        assert_eq!(s.switch_to, Some(PathBuf::from("/d/projects/acme2")));
        assert_eq!(s.save_as.as_deref(), Some("acme2"));
    }

    #[test]
    fn a_right_click_on_the_project_name_opens_the_project_menu() {
        let right_click = |s: &mut crate::app::AppState| {
            let (_, hits) = draw(s, 200, 30);
            let cell = (0..30u16)
                .flat_map(|y| (0..200u16).map(move |x| (x, y)))
                .find(|&(x, y)| {
                    matches!(hits.hit(x, y), Some(HitTarget::Button(a)) if **a == Action::ProjectOpen)
                });
            let Some((x, y)) = cell else {
                panic!("no project label");
            };
            s.apply(Action::ContextMenuAt(crate::action::MouseAt {
                column: x,
                row: y,
                target: hits.hit(x, y).cloned(),
                mods: Mods::NONE,
            }));
        };
        let mut s = temporary_app();
        right_click(&mut s);
        let Some(crate::app::Overlay::Menu(m)) = &s.overlay else {
            panic!("no menu");
        };
        assert!(m
            .item(&Action::ProjectSaveAs)
            .is_some_and(|i| i.disabled.is_none()));
        assert!(m.item(&Action::ProjectOpen).is_some());
        // Running a row runs its action.
        s.overlay = None;
        // Not temporary: Save project as… is there, disabled.
        let mut s = app();
        right_click(&mut s);
        let Some(crate::app::Overlay::Menu(m)) = &s.overlay else {
            panic!("no menu");
        };
        assert!(m
            .item(&Action::ProjectSaveAs)
            .is_some_and(|i| i.disabled.is_some()));
    }
}
