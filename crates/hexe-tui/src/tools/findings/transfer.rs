//! The Export findings and Import findings dialogs (V5): a Findings-drawn
//! modal in a `[text_input]` chain (as the Run a tool form), so typing
//! reaches the path field as [`Action::Key`].
//!
//! Export: format (Markdown, Markdown folder, JSON), which findings (all,
//! the filtered list, the selected one), statuses (all but False positive
//! by default), evidence bytes yes/no, redaction (on for Markdown, off for
//! JSON, following the format until toggled) and a path (`~` is the home
//! directory). Import: a path. Every control is
//! clickable ([`FindingsCmd::TransferPick`]); Enter exports or imports,
//! Esc cancels. The engine does the work; the dialog waits for its reply.

use hexe_core::findings::export::ExportFormat;
use hexe_core::findings::Status;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

use super::actions::{new_word, FindingsCmd};
use super::render::Nodes;
use super::tree::Ids;
use crate::action::Action;
use crate::engine::RequestId;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::jobs::render::{input_line, label_style, modal_frame, FORM_MAX_WIDTH};
use crate::tools::proxy::columns;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::RenderCx;
use crate::ui::escape::escaped;
use crate::ui::width;

/// Export or import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    /// Export findings.
    Export,
    /// Import findings.
    Import,
}

/// Which findings an export takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every finding.
    All,
    /// Those the list's filters show.
    Filtered,
    /// The selected (open) finding.
    Selected,
}

impl Scope {
    pub(super) const ALL: [Scope; 3] = [Self::All, Self::Filtered, Self::Selected];
}

/// A row of the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// Format chips.
    Format,
    /// Scope chips.
    Scope,
    /// Status chips.
    Statuses,
    /// Include evidence bytes.
    Bytes,
    /// Redact credential headers.
    Redact,
    /// The path.
    Path,
}

impl Field {
    /// Every row, in display order.
    pub const ALL: [Field; 6] = [
        Self::Format,
        Self::Scope,
        Self::Statuses,
        Self::Bytes,
        Self::Redact,
        Self::Path,
    ];

    pub(super) fn index(self) -> u8 {
        match self {
            Self::Format => 0,
            Self::Scope => 1,
            Self::Statuses => 2,
            Self::Bytes => 3,
            Self::Redact => 4,
            Self::Path => 5,
        }
    }

    fn of(n: u8) -> Option<Self> {
        Self::ALL.get(usize::from(n)).copied()
    }
}

/// What feeding the dialog an action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Export or import now.
    Submit,
    /// Close.
    Cancel,
    /// Something changed.
    Edited,
    /// Not for the dialog.
    Ignored,
}

/// The default export path for `format` (Enter works at once).
pub fn default_path(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Markdown => "~/hexe-findings.md",
        ExportFormat::MarkdownDir => "~/hexe-findings",
        ExportFormat::Json => "~/hexe-findings.json",
    }
}

/// The open dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferForm {
    /// Export or import.
    pub kind: TransferKind,
    /// Export format.
    pub format: ExportFormat,
    /// Which findings.
    pub scope: Scope,
    /// Included statuses, in [`Status::ALL`] order.
    pub statuses: [bool; 5],
    /// The status chip the keyboard is on.
    pub status_at: usize,
    /// Include evidence bytes.
    pub include_bytes: bool,
    /// Redact credential headers.
    pub redact: bool,
    /// Redact was toggled (a format change no longer sets it).
    pub redact_edited: bool,
    /// The path as typed.
    pub path: LineInput,
    /// The path was typed (a format change no longer swaps it).
    pub path_edited: bool,
    /// Tab completion of the path (rule 12), asked of the engine off the
    /// UI thread and applied when its answer lands.
    pub path_complete: crate::ui::kit::form::PathComplete,
    /// Focused row.
    pub focus: Field,
    /// Why the last attempt failed (shown in `danger`).
    pub error: Option<String>,
    /// The engine request in flight.
    pub waiting: Option<RequestId>,
    /// How many findings there are, and how many the filters show (when
    /// filtered), for the scope chips.
    pub counts: (Option<u64>, Option<u64>),
    /// The selected finding's number, if one is open.
    pub selected: Option<u32>,
    /// The path last sent, as shown (`~/…`): an error naming it is cut
    /// from the left so its reason stays readable.
    pub sent_path: Option<String>,
    /// The path last sent, as the engine writes it in errors (expanded).
    pub sent_raw: Option<String>,
    /// The launch directory as shown (`~/src/app`), which a relative path
    /// starts from (§17 request 19); read once when the dialog opens.
    pub launch_dir: Option<String>,
}

impl TransferForm {
    /// The export dialog: Markdown to the default path, all findings (the
    /// filtered ones while a filter is set), all statuses but False
    /// positive, bytes included, redacted (Markdown leaves the machine).
    pub fn export(all: Option<u64>, filtered: Option<u64>, selected: Option<u32>) -> Self {
        Self {
            kind: TransferKind::Export,
            format: ExportFormat::Markdown,
            scope: if filtered.is_some() {
                Scope::Filtered
            } else {
                Scope::All
            },
            statuses: Status::ALL.map(|s| s != Status::FalsePositive),
            status_at: 0,
            include_bytes: true,
            redact: true,
            redact_edited: false,
            // Selected: typing replaces it, Enter keeps it.
            path: LineInput::selected(default_path(ExportFormat::Markdown)),
            path_edited: false,
            path_complete: crate::ui::kit::form::PathComplete::default(),
            focus: Field::Format,
            error: None,
            waiting: None,
            counts: (all, filtered),
            selected,
            sent_path: None,
            sent_raw: None,
            launch_dir: launch_dir(),
        }
    }

    /// The import dialog: the default JSON path, selected (typing
    /// replaces it, Enter keeps it), as Export does.
    pub fn import() -> Self {
        Self {
            kind: TransferKind::Import,
            path: LineInput::selected(default_path(ExportFormat::Json)),
            focus: Field::Path,
            ..Self::export(None, None, None)
        }
    }

    /// Remembers the path just sent: `raw` as the engine names it, `shown`
    /// as the user reads it (`~/…`).
    pub fn sent(&mut self, raw: String, shown: String) {
        self.sent_raw = Some(raw);
        self.sent_path = Some(shown);
    }

    /// `error` for the dialog after `lead`, the sent path written as shown
    /// (`/home/u/x.md` → `~/x.md`) so it can be cut from the left.
    pub fn set_failure(&mut self, lead: &str, error: &str) {
        let mut text = columns::clean(error);
        if let (Some(raw), Some(shown)) = (&self.sent_raw, &self.sent_path) {
            if !raw.is_empty() {
                text = text.replacen(raw.as_str(), shown, 1);
            }
        }
        self.waiting = None;
        self.error = Some(format!("{lead} · {text}"));
    }

    /// The modal's title.
    pub fn title(&self) -> &'static str {
        match self.kind {
            TransferKind::Export => "Export findings",
            TransferKind::Import => "Import findings",
        }
    }

    /// The included statuses.
    pub fn chosen_statuses(&self) -> Vec<Status> {
        Status::ALL
            .into_iter()
            .zip(self.statuses)
            .filter_map(|(s, on)| on.then_some(s))
            .collect()
    }

    pub(super) fn rows(&self) -> &'static [Field] {
        match self.kind {
            TransferKind::Export => &Field::ALL,
            TransferKind::Import => &[Field::Path],
        }
    }

    pub(super) fn scope_ok(&self, s: Scope) -> bool {
        match s {
            Scope::All => true,
            Scope::Filtered => self.counts.1.is_some(),
            Scope::Selected => self.selected.is_some(),
        }
    }

    fn step_focus(&mut self, forward: bool) {
        let rows = self.rows();
        let n = rows.len();
        let at = rows.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.focus = rows.get(next).copied().unwrap_or(Field::Path);
    }

    fn set_format(&mut self, format: ExportFormat) {
        if format == self.format {
            return;
        }
        self.format = format;
        // An untouched path follows the format (`.md` → folder → `.json`).
        if !self.path_edited {
            self.path = LineInput::selected(default_path(format));
        }
        // So does an untouched Redact: on for the reports that leave the
        // machine, off for the JSON that Import reads back.
        if !self.redact_edited {
            self.redact = format != ExportFormat::Json;
        }
    }

    fn toggle_redact(&mut self) {
        self.redact = !self.redact;
        self.redact_edited = true;
    }

    fn cycle_format(&mut self, forward: bool) {
        let all = ExportFormat::ALL;
        let at = all.iter().position(|f| *f == self.format).unwrap_or(0);
        let n = all.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(f) = all.get(next) {
            self.set_format(*f);
        }
    }

    fn cycle_scope(&mut self, forward: bool) {
        let all = Scope::ALL;
        let at = all.iter().position(|s| *s == self.scope).unwrap_or(0);
        for k in 1..=all.len() {
            let i = if forward {
                (at + k) % all.len()
            } else {
                (at + all.len() * 2 - k) % all.len()
            };
            if let Some(s) = all.get(i).copied().filter(|s| self.scope_ok(*s)) {
                self.scope = s;
                return;
            }
        }
    }

    fn toggle_status(&mut self, i: usize) {
        if let Some(on) = self.statuses.get_mut(i) {
            *on = !*on;
        }
        self.status_at = i.min(Status::ALL.len() - 1);
    }

    /// A click on control `value` of row `field`.
    pub fn pick(&mut self, field: u8, value: u8) -> Outcome {
        let Some(field) = Field::of(field).filter(|f| self.rows().contains(f)) else {
            return Outcome::Ignored;
        };
        self.focus = field;
        self.error = None;
        let v = usize::from(value);
        match field {
            Field::Format => {
                if let Some(f) = ExportFormat::ALL.get(v) {
                    self.set_format(*f);
                }
            }
            Field::Scope => {
                if let Some(s) = Scope::ALL.get(v).copied() {
                    if self.scope_ok(s) {
                        self.scope = s;
                    } else {
                        self.error = Some(match s {
                            Scope::Filtered => "No filter is set".to_owned(),
                            _ => "No finding is selected".to_owned(),
                        });
                    }
                }
            }
            Field::Statuses => self.toggle_status(v),
            Field::Bytes => self.include_bytes = !self.include_bytes,
            Field::Redact => self.toggle_redact(),
            Field::Path => {}
        }
        Outcome::Edited
    }

    /// Feeds the dialog an action.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        let plain = |m: Mods| m == Mods::NONE;
        match action {
            Action::FocusNext => {
                self.step_focus(true);
                return Outcome::Edited;
            }
            Action::FocusPrev => {
                self.step_focus(false);
                return Outcome::Edited;
            }
            Action::Confirm => return Outcome::Submit,
            Action::Cancel => return Outcome::Cancel,
            Action::Key(c) if plain(c.mods) && c.key == Key::Enter => return Outcome::Submit,
            Action::Key(c) if c.key == Key::Esc => return Outcome::Cancel,
            Action::Key(c) if plain(c.mods) && matches!(c.key, Key::Up | Key::Down) => {
                self.step_focus(c.key == Key::Down);
                return Outcome::Edited;
            }
            Action::Findings(FindingsCmd::TransferPick { field, value }) => {
                return self.pick(*field, *value);
            }
            _ => {}
        }
        let key = match action {
            Action::Key(c) if plain(c.mods) => Some(c.key),
            _ => None,
        };
        let (left, right, space) = (
            key == Some(Key::Left),
            key == Some(Key::Right),
            key == Some(Key::Char(' ')),
        );
        match self.focus {
            Field::Path => {
                return match self.path.handle(action) {
                    InputOutcome::Commit => Outcome::Submit,
                    InputOutcome::Cancel => Outcome::Cancel,
                    InputOutcome::Edited => {
                        self.path_edited = true;
                        // The old completion no longer describes this text.
                        self.path_complete.edited();
                        self.error = None;
                        Outcome::Edited
                    }
                    InputOutcome::Ignored => Outcome::Ignored,
                };
            }
            Field::Format if left || right || space => self.cycle_format(!left),
            Field::Scope if left || right || space => self.cycle_scope(!left),
            Field::Statuses if left => self.status_at = self.status_at.saturating_sub(1),
            Field::Statuses if right => {
                self.status_at = (self.status_at + 1).min(Status::ALL.len() - 1);
            }
            Field::Statuses if space => self.toggle_status(self.status_at),
            Field::Bytes if left || right || space => self.include_bytes = !self.include_bytes,
            Field::Redact if left || right || space => self.toggle_redact(),
            _ => return Outcome::Ignored,
        }
        self.error = None;
        Outcome::Edited
    }

    /// The help line for the focused row, and whether it is a warning
    /// (an error replaces it).
    pub(crate) fn help(&self) -> (String, bool) {
        if let Some(rel) = self.relative_help() {
            return (rel, false);
        }
        if self.kind == TransferKind::Import {
            return (
                "A hexe.findings/v1 JSON export · ~ is your home".into(),
                false,
            );
        }
        // Import refuses a JSON export without bytes: said before Enter,
        // whichever row has focus.
        if self.format == ExportFormat::Json && !self.include_bytes {
            return (
                "Without bytes this JSON cannot be imported back".into(),
                true,
            );
        }
        let text = match self.focus {
            Field::Format => match self.format {
                ExportFormat::Markdown => "One file · each message shows its first 64 KiB",
                ExportFormat::MarkdownDir => "A folder: index.md and one file per finding",
                ExportFormat::Json => "hexe.findings/v1 · Import findings reads it back",
            },
            // An unavailable chip says why (it is drawn disabled).
            Field::Scope => match (
                self.scope_ok(Scope::Filtered),
                self.scope_ok(Scope::Selected),
            ) {
                (false, false) => "No filter is set · no finding is open",
                (false, true) => "No filter is set · All exports every finding",
                (true, false) => "No finding is open",
                (true, true) => "Filtered: what the list shows now",
            },
            Field::Statuses => return (self.status_help(), false),
            Field::Bytes => "Requests, responses and attachments",
            Field::Redact if self.format == ExportFormat::Json && self.redact => {
                "Masked values stay masked if imported"
            }
            Field::Redact => "Authorization, Cookie, Set-Cookie, X-Api-Key… values",
            Field::Path => "~ is your home · an existing file is replaced only if you confirm",
        };
        (text.to_owned(), false)
    }

    /// On the Path row with a relative path typed: where it starts
    /// (`Relative to ~/src/app · ~ is your home`, the folder cut from the
    /// left).
    fn relative_help(&self) -> Option<String> {
        let typed = self.path.text();
        let typed = typed.trim();
        let relative = !typed.is_empty()
            && !typed.starts_with('~')
            && std::path::Path::new(typed).is_relative();
        if self.focus != Field::Path || !relative {
            return None;
        }
        let dir = self.launch_dir.as_deref()?;
        Some(format!(
            "Relative to {} · ~ is your home",
            super::clip_left(dir, 32)
        ))
    }

    /// The Status help: the chip under the cursor in full, and its state
    /// (`Not real · not exported · Space includes it`).
    fn status_help(&self) -> String {
        let at = self.status_at.min(Status::ALL.len() - 1);
        let label = Status::ALL.get(at).map_or("", |s| s.label());
        if self.statuses.get(at).copied().unwrap_or(false) {
            format!("{label} · exported · Space leaves it out")
        } else {
            format!("{label} · not exported · Space includes it")
        }
    }

    /// The key line for `w` cells (`Esc cancels` never drops out;
    /// `Tab next field` is the first to go, as in Run a tool).
    fn keys(&self, w: u16) -> &'static str {
        let tiers: &[&'static str] = match self.kind {
            TransferKind::Export => &[
                "Enter exports · Space toggles · ←→ change · Tab next field · Esc cancels",
                "Enter exports · Space toggles · ←→ change · Esc cancels",
                "Enter exports · Esc cancels",
            ],
            // One row: Tab has nowhere to go.
            TransferKind::Import => &["Enter imports · Esc cancels"],
        };
        tiers
            .iter()
            .copied()
            .find(|t| width(t) <= w)
            .unwrap_or("Esc cancels")
    }
}

/// `text` word-wrapped to `w` cells (a word wider than `w` is split).
fn wrap(text: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut at = 0;
    for word in text.split(' ') {
        let ww = columns::cells(word);
        if at > 0 && at + 1 + ww <= w {
            line.push(' ');
            line.push_str(word);
            at += 1 + ww;
            continue;
        }
        if at > 0 {
            lines.push(std::mem::take(&mut line));
            at = 0;
        }
        for c in word.chars() {
            let cw = c.width().unwrap_or(0);
            if at + cw > w && at > 0 {
                lines.push(std::mem::take(&mut line));
                at = 0;
            }
            line.push(c);
            at += cw;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// The first `max` of `lines`, the last ending in `…` when more were cut.
fn first_n(mut lines: Vec<String>, w: usize, max: usize) -> Vec<String> {
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            *last = columns::fit(&format!("{last} …"), u16::try_from(w).unwrap_or(u16::MAX));
        }
    }
    lines
}

/// The launch directory as the Path help names it (`~/…`), cleaned.
fn launch_dir() -> Option<String> {
    let dir = std::env::current_dir().ok()?;
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    Some(columns::clean(&super::display_path(&dir, home.as_deref())))
}

/// An error wrapped into at most two lines of `w` cells (§16 request 1).
/// When it needs more, the path in it (`path`, up to the next ` · `) is
/// cut from the left, as the success toast does, so the reason after it
/// stays; only then is the second line cut.
#[cfg(test)]
pub(crate) fn error_lines(text: &str, path: Option<&str>, w: usize) -> Vec<String> {
    error_lines_max(text, path, w, 2)
}

/// [`error_lines`] with room for `max` (at least two) lines: the dialog
/// grows for a long reason (QA-202: the whole `expected one of …` list).
pub(crate) fn error_lines_max(text: &str, path: Option<&str>, w: usize, max: usize) -> Vec<String> {
    let max = max.max(2);
    let lines = wrap(text, w);
    if lines.len() <= max {
        return lines;
    }
    let span = path.filter(|p| !p.is_empty()).and_then(|p| {
        let a = text.find(p)?;
        let b = text[a..].find(" · ").map_or(text.len(), |k| a + k);
        Some((a, b))
    });
    let Some((a, b)) = span else {
        return first_n(lines, w, max);
    };
    let (head, p, tail) = (&text[..a], &text[a..b], &text[b..]);
    let n = p.chars().count();
    let cut = |keep: usize| {
        let rest: String = p.chars().skip(n.saturating_sub(keep)).collect();
        format!("{head}…{rest}{tail}")
    };
    if wrap(&cut(0), w).len() > max {
        return first_n(wrap(&cut(0), w), w, max);
    }
    // The most of the path that still fits (keeping less never needs more
    // lines), by bisection so a render stays cheap.
    let (mut lo, mut hi) = (0usize, n.saturating_sub(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if wrap(&cut(mid), w).len() <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    wrap(&cut(lo), w)
}

/// Label column width.
const LABEL_W: u16 = 11;

/// Draws the dialog over the tool's `area`; its controls are placed as
/// the nodes of Findings' tree (ST5, `super::tree`).
pub(super) fn render(
    f: &TransferForm,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let rows = f.rows();
    let fields = u16::try_from(rows.len()).unwrap_or(1);
    // Blank, fields, blank, help, keys, buttons; the blanks go first when
    // the screen is short (60×16 keeps them).
    let full = fields + 5;
    let room = area.height.saturating_sub(2);
    let gaps = room >= full;
    let mut need = if gaps { full } else { fields + 3 };
    // An error wider than two lines grows the dialog while there is room
    // (QA-202), then is cut as before.
    let text_w = area
        .width
        .saturating_sub(2)
        .min(FORM_MAX_WIDTH)
        .saturating_sub(2 + 4);
    let error = f.error.as_ref().map(|e| {
        let max = 2 + usize::from(room.saturating_sub(need));
        error_lines_max(e, f.sent_path.as_deref(), usize::from(text_w), max)
    });
    let extra = error
        .as_ref()
        .map_or(0, |l| u16::try_from(l.len().saturating_sub(2)).unwrap_or(0));
    need += extra;
    let inner = modal_frame(f.title(), area, need, frame, hits, theme);
    if inner.height < need || inner.width < 30 {
        return;
    }
    let top = inner.y + u16::from(gaps);
    let line = |k: u16| Rect::new(inner.x + 2, top + k, inner.width.saturating_sub(4), 1);
    for (k, field) in rows.iter().enumerate() {
        let r = line(u16::try_from(k).unwrap_or(0));
        let focused = f.focus == *field;
        let label = match field {
            Field::Format => "Format",
            Field::Scope => "Findings",
            Field::Statuses => "Status",
            Field::Bytes => "Evidence",
            Field::Redact => "Redact",
            Field::Path => "Path",
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label, label_style(focused, theme))),
            Rect {
                width: LABEL_W.min(r.width),
                ..r
            },
        );
        let field_rect = Rect {
            x: r.x + LABEL_W,
            width: r.width.saturating_sub(LABEL_W),
            ..r
        };
        match field {
            Field::Format => {
                let chips: Vec<Chip> = ExportFormat::ALL
                    .iter()
                    .map(|x| Chip::new(x.label().to_owned(), *x == f.format))
                    .collect();
                chips_row(
                    f, &chips, *field, field_rect, focused, None, frame, hits, nodes, cx,
                );
            }
            Field::Scope => {
                let n = |c: Option<u64>| c.map(|c| format!(" {c}")).unwrap_or_default();
                let chips: Vec<Chip> = Scope::ALL
                    .iter()
                    .map(|s| {
                        let label = match s {
                            Scope::All => format!("All{}", n(f.counts.0)),
                            Scope::Filtered => format!("Filtered{}", n(f.counts.1)),
                            Scope::Selected => match f.selected {
                                Some(seq) => format!("Selected F-{seq}"),
                                None => "Selected".to_owned(),
                            },
                        };
                        Chip {
                            label,
                            on: *s == f.scope,
                            enabled: f.scope_ok(*s),
                        }
                    })
                    .collect();
                chips_row(
                    f, &chips, *field, field_rect, focused, None, frame, hits, nodes, cx,
                );
            }
            Field::Statuses => {
                let chips: Vec<Chip> = Status::ALL
                    .iter()
                    .zip(f.statuses)
                    .map(|(s, on)| Chip::new(export_word(*s).to_owned(), on))
                    .collect();
                let cursor = focused.then_some(f.status_at);
                chips_row(
                    f, &chips, *field, field_rect, focused, cursor, frame, hits, nodes, cx,
                );
            }
            Field::Bytes | Field::Redact => {
                // A click on the label toggles too (§16 fold 16).
                nodes.place(
                    hits,
                    Rect {
                        width: width(label).min(r.width),
                        ..r
                    },
                    Ids::pick(f, *field, 0),
                );
                let (on, text) = if *field == Field::Bytes {
                    // `Exchange` and `Attachment`, as Detail names evidence.
                    (f.include_bytes, "include exchanges and attachments")
                } else {
                    (f.redact, "mask credential headers")
                };
                let mark = if on { "[x] " } else { "[ ] " };
                // `[x]` lines up with the chips' brackets above.
                let field_rect = Rect {
                    x: field_rect.x.saturating_sub(1),
                    width: field_rect.width.saturating_add(1),
                    ..field_rect
                };
                let shown = columns::fit(&format!("{mark}{text}"), field_rect.width);
                let style = if focused {
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                };
                frame.render_widget(Paragraph::new(Span::styled(shown, style)), field_rect);
                let w = u16::try_from(columns::cells(&format!("{mark}{text}")))
                    .unwrap_or(u16::MAX)
                    .min(field_rect.width);
                nodes.place(
                    hits,
                    Rect {
                        width: w,
                        ..field_rect
                    },
                    Ids::pick(f, *field, 0),
                );
                if focused {
                    frame.set_cursor_position(Position::new(field_rect.x + 1, field_rect.y));
                }
            }
            Field::Path => {
                nodes.place(hits, field_rect, Ids::pick(f, *field, 0));
                let placeholder = match f.kind {
                    TransferKind::Import => default_path(ExportFormat::Json),
                    TransferKind::Export => default_path(f.format),
                };
                input_line(&f.path, field_rect, focused, placeholder, frame, theme);
            }
        }
    }
    let after = fields + u16::from(gaps);
    let keys = line(after + 1);
    // An error wraps over the help and key lines (and the rows the dialog
    // grew by), so its reason is never cut (§16 request 1); the key line
    // returns once it clears.
    let (lines, style) = match (error, f.waiting) {
        (Some(e), _) => (e, Style::default().fg(theme.danger)),
        (None, Some(_)) => (
            vec![match f.kind {
                TransferKind::Export => "Exporting…".to_owned(),
                TransferKind::Import => "Importing…".to_owned(),
            }],
            theme.muted(),
        ),
        (None, None) => {
            let (text, warn) = f.help();
            let style = if warn {
                Style::default().fg(theme.warn)
            } else {
                theme.muted()
            };
            (vec![text], style)
        }
    };
    let rows_for_text = (0..2 + extra).map(|k| line(after + k));
    for (r, text) in rows_for_text.zip(&lines) {
        frame.render_widget(
            Paragraph::new(Line::from(escaped(text, style, theme, r.width))),
            r,
        );
    }
    if lines.len() < 2 {
        frame.render_widget(
            Paragraph::new(Line::from(escaped(
                f.keys(keys.width),
                theme.muted(),
                theme,
                keys.width,
            ))),
            keys,
        );
    }
    let y = inner.y + inner.height - 1;
    let verb = match f.kind {
        TransferKind::Export => "[ Export ]",
        TransferKind::Import => "[ Import ]",
    };
    let texts = [verb, "[ Cancel ]"];
    let gap: u16 = 3;
    let total = texts.iter().map(|t| width(t)).sum::<u16>() + gap;
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for (i, ((text, action), id)) in texts
        .iter()
        .zip([Action::Confirm, Action::Cancel])
        .zip([Ids::dialog_button("submit"), Ids::dialog_button("cancel")])
        .enumerate()
    {
        let w = width(text).min(inner.right().saturating_sub(x));
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(*text, theme.button(false, i == 0))),
            r,
        );
        nodes.place_as(hits, r, id, HitTarget::ReleaseButton(Box::new(action)));
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// One chip of a row.
struct Chip {
    /// Its name (`All 5`).
    label: String,
    /// Chosen.
    on: bool,
    /// Can be chosen (`Filtered` with no filter set cannot).
    enabled: bool,
}

impl Chip {
    fn new(label: String, on: bool) -> Self {
        Self {
            label,
            on,
            enabled: true,
        }
    }
}

/// A run of chips (`[on]` selected, ` off ` muted, unavailable ones
/// `text_disabled`), each a button; the keyboard cursor (statuses) is
/// underlined.
#[allow(clippy::too_many_arguments)]
fn chips_row(
    form: &TransferForm,
    chips: &[Chip],
    field: Field,
    r: Rect,
    focused: bool,
    cursor: Option<usize>,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // Chips carry a cell of padding: start one early so the names line up
    // with the other fields.
    let mut x = r.x.saturating_sub(1);
    let mut caret = None;
    for (i, chip) in chips.iter().enumerate() {
        let (label, on) = (&chip.label, &chip.on);
        let text = if *on {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        };
        let w = width(&text);
        if x + w > r.right() {
            break;
        }
        let mut style = if *on {
            let s = theme.selected();
            if focused {
                s.add_modifier(Modifier::BOLD)
            } else {
                s
            }
        } else if chip.enabled {
            theme.muted()
        } else {
            Style::default().fg(theme.text_disabled)
        };
        if cursor == Some(i) {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        let chip = Rect::new(x, r.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), chip);
        nodes.place(hits, chip, Ids::pick(form, field, i));
        let here = match cursor {
            Some(c) => c == i,
            None => *on,
        };
        if here {
            caret = Some(x + 1);
        }
        x = x.saturating_add(w).saturating_add(1);
    }
    if focused {
        if let Some(cx_) = caret {
            frame.set_cursor_position(Position::new(cx_, r.y));
        }
    }
}

/// A status as the dialog's row of chips names it: short, all five fit.
fn export_word(s: Status) -> &'static str {
    match s {
        Status::Draft => new_word!(lower),
        Status::Confirmed => "confirmed",
        Status::FalsePositive => "fp",
        Status::Fixed => "fixed",
        Status::Retest => "retest",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    #[test]
    fn defaults_exclude_false_positives_and_follow_the_filter() {
        let f = TransferForm::export(Some(12), None, Some(3));
        assert_eq!(f.scope, Scope::All);
        assert_eq!(
            f.chosen_statuses(),
            vec![
                Status::Draft,
                Status::Confirmed,
                Status::Fixed,
                Status::Retest
            ]
        );
        assert!(
            f.include_bytes && f.redact,
            "Markdown is redacted by default"
        );
        assert_eq!(f.path.text(), "~/hexe-findings.md");
        let g = TransferForm::export(Some(12), Some(3), None);
        assert_eq!(g.scope, Scope::Filtered);
    }

    #[test]
    fn keys_cycle_toggle_and_step() {
        let mut f = TransferForm::export(Some(5), None, None);
        f.handle(&key(Key::Right));
        assert_eq!(f.format, ExportFormat::MarkdownDir);
        assert_eq!(
            f.path.text(),
            "~/hexe-findings",
            "an untouched path follows"
        );
        f.handle(&key(Key::Right));
        assert_eq!(f.format, ExportFormat::Json);
        assert_eq!(f.path.text(), "~/hexe-findings.json");
        f.handle(&key(Key::Down));
        assert_eq!(f.focus, Field::Scope);
        // Filtered and Selected are not available: All stays.
        f.handle(&key(Key::Right));
        assert_eq!(f.scope, Scope::All);
        f.handle(&Action::FocusNext);
        assert_eq!(f.focus, Field::Statuses);
        f.handle(&key(Key::Right));
        f.handle(&key(Key::Right));
        f.handle(&key(Key::Char(' ')));
        assert!(f.statuses[2], "False positive toggled on");
        f.handle(&key(Key::Down));
        f.handle(&key(Key::Char(' ')));
        assert!(!f.include_bytes);
        f.handle(&key(Key::Down));
        f.handle(&key(Key::Char(' ')));
        assert!(f.redact);
        f.handle(&key(Key::Down));
        assert_eq!(f.focus, Field::Path);
        f.handle(&key(Key::Char('x')));
        assert_eq!(f.path.text(), "x", "typing replaces the selected path");
        assert!(f.path_edited);
        f.pick(0, 0);
        assert_eq!(f.path.text(), "x", "an edited path stays");
        assert_eq!(f.focus, Field::Format, "a click focuses its row");
        assert_eq!(f.handle(&key(Key::Enter)), Outcome::Submit);
        assert_eq!(f.handle(&Action::Cancel), Outcome::Cancel);
        f.handle(&key(Key::Up));
        assert_eq!(f.focus, Field::Path, "wraps");
    }

    #[test]
    fn clicks_pick_and_explain_unavailable_scopes() {
        let mut f = TransferForm::export(Some(5), None, None);
        assert_eq!(f.pick(1, 2), Outcome::Edited);
        assert_eq!(f.scope, Scope::All);
        assert_eq!(f.error.as_deref(), Some("No finding is selected"));
        let mut g = TransferForm::export(Some(5), Some(2), Some(4));
        g.pick(1, 2);
        assert_eq!(g.scope, Scope::Selected);
        g.pick(2, 0);
        assert!(!g.statuses[0]);
        g.pick(4, 0);
        assert!(!g.redact, "toggled off from the Markdown default");
        assert_eq!(g.focus, Field::Redact);
        assert_eq!(g.pick(9, 0), Outcome::Ignored);
        // Import has the path only.
        let mut i = TransferForm::import();
        assert_eq!(i.pick(0, 1), Outcome::Ignored);
        i.handle(&Action::FocusNext);
        assert_eq!(i.focus, Field::Path);
    }

    /// §16 request 3: Redact is on for both Markdown formats and off for
    /// JSON, following the format until the user toggles it.
    #[test]
    fn redact_follows_the_format_until_toggled() {
        let mut f = TransferForm::export(Some(5), None, None);
        assert!(f.redact, "Markdown");
        f.pick(0, 1);
        assert!(f.redact, "Markdown folder");
        f.pick(0, 2);
        assert!(!f.redact, "JSON is the backup Import reads back");
        f.pick(0, 0);
        assert!(f.redact);
        // Toggled: it stays as the user left it.
        f.focus = Field::Redact;
        f.handle(&key(Key::Char(' ')));
        assert!(!f.redact && f.redact_edited);
        f.pick(0, 2);
        f.pick(0, 1);
        assert!(!f.redact, "an edited Redact no longer follows");
    }

    /// §16 requests 2, 4 and 9: the help line warns about JSON without
    /// bytes on any row, explains masked imports, says why a scope chip
    /// is unavailable and names the status chip in full.
    #[test]
    fn help_warns_explains_and_names() {
        let mut f = TransferForm::export(Some(5), None, None);
        f.pick(0, 2);
        f.pick(3, 0);
        assert!(!f.include_bytes);
        for field in Field::ALL {
            f.focus = field;
            assert_eq!(
                f.help(),
                (
                    "Without bytes this JSON cannot be imported back".to_owned(),
                    true
                ),
                "{field:?}"
            );
        }
        f.pick(3, 0);
        f.pick(4, 0);
        assert!(f.redact);
        assert_eq!(f.help().0, "Masked values stay masked if imported");
        f.pick(0, 0);
        assert_ne!(f.help().0, "Masked values stay masked if imported");

        f.focus = Field::Scope;
        assert_eq!(f.help().0, "No filter is set · no finding is open");
        let mut g = TransferForm::export(Some(5), None, Some(3));
        g.focus = Field::Scope;
        assert_eq!(g.help().0, "No filter is set · All exports every finding");
        let mut g = TransferForm::export(Some(5), Some(2), None);
        g.focus = Field::Scope;
        assert_eq!(g.help().0, "No finding is open");
        let mut g = TransferForm::export(Some(5), Some(2), Some(3));
        g.focus = Field::Scope;
        assert_eq!(g.help().0, "Filtered: what the list shows now");

        let mut s = TransferForm::export(Some(5), None, None);
        s.focus = Field::Statuses;
        assert_eq!(s.help().0, "Draft · exported · Space leaves it out");
        s.handle(&key(Key::Right));
        s.handle(&key(Key::Right));
        assert_eq!(
            s.help(),
            (
                "False positive · not exported · Space includes it".to_owned(),
                false
            )
        );
        s.handle(&key(Key::Char(' ')));
        assert_eq!(
            s.help().0,
            "False positive · exported · Space leaves it out"
        );
    }

    /// §16 request 8 and fold 16: Import prefills the JSON path selected
    /// and has no `Tab next`; Export names `←→ change` before Tab.
    #[test]
    fn import_prefills_and_key_lines_fit() {
        let mut i = TransferForm::import();
        assert_eq!(i.path.text(), "~/hexe-findings.json");
        assert!(i.path.selection().is_some(), "selected");
        assert_eq!(i.keys(200), "Enter imports · Esc cancels");
        i.handle(&key(Key::Char('x')));
        assert_eq!(i.path.text(), "x", "typing replaces it");
        let e = TransferForm::export(None, None, None);
        assert_eq!(
            e.keys(200),
            "Enter exports · Space toggles · ←→ change · Tab next field · Esc cancels"
        );
        assert_eq!(
            e.keys(66),
            "Enter exports · Space toggles · ←→ change · Esc cancels"
        );
        assert_eq!(e.keys(52), "Enter exports · Esc cancels");
    }

    /// §16 request 1: an error takes two lines; a long path in it is cut
    /// from the left so the reason after it stays.
    #[test]
    fn errors_wrap_and_cut_paths_from_the_left() {
        let short = "Not imported · F-1 is already in this project · nothing changed";
        assert_eq!(error_lines(short, None, 66), vec![short.to_owned()]);
        let lines = error_lines(short, None, 41);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines.join(" "), short, "wrapped, nothing lost");

        let path = "~/clients/acme-corp/2026/q4/web-assessment/reports/final/hexe-findings.md";
        let text = format!("Not exported · {path} is a symbolic link · not written");
        let lines = error_lines(&text, Some(path), 41);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let joined = lines.join(" ");
        assert!(
            joined.ends_with("hexe-findings.md is a symbolic link · not written"),
            "{joined}"
        );
        assert!(joined.starts_with("Not exported · …"), "{joined}");
        for l in &lines {
            assert!(columns::cells(l) <= 41, "{l}");
        }
        // Without a known path the second line is cut, never a third.
        let lines = error_lines(&text, None, 41);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        // Degenerate widths never panic.
        assert!(!error_lines(&text, Some(path), 1).is_empty());
        assert_eq!(error_lines("", None, 10), vec![String::new()]);
    }
}
