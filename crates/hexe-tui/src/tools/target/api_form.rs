//! "Import API description…" (OPENAPI, `docs/ux/openapi-import.md`): what
//! the file says, what was left out, and the server address its paths go
//! under. The addresses come from the file (and, for a response, from where
//! it was served); the field holds the one that is used, so a relative or
//! wrong one can be corrected. Everything the file says is untrusted text:
//! escaped, cut to its row, marked in the tree.

use hexe_core::apispec::Notes;
use hexe_core::assets::{api_server, ApiImport, ApiSource};
use hexe_core::field::FieldKind;
use hexe_core::scope::{ScopeStatus, UrlParts};
use hexe_core::sitemap::ScopeView;
use hexe_core::tree::{ActionKind, ActionName, NodeId, NodeSpec, NodeState, Role, TreeText};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::TargetCmd;
use super::nodes::{act, owned, slot, Ids, Placer};
use super::remove::thousands;
use super::render::{buttons_with, input_line, modal_frame_w};
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::{InputOutcome, LineInput};
use crate::theme::Theme;
use crate::tools::proxy::columns;

/// The prompt's and the form's title.
pub(crate) const TITLE: &str = "Import API description";
const KEYS: &str = "↑↓ address · type to change it · Enter imports · Esc cancels";
const PLACEHOLDER: &str = "https://api.example.com/v1";
/// Address rows shown at once.
const ROWS: usize = 4;
const MAX_WIDTH: u16 = 84;

/// What a key or click did.
#[derive(Debug)]
pub(crate) enum FormOutcome {
    /// Still open.
    Open,
    /// Import this.
    Import(Box<ApiImport>),
    /// Closed.
    Cancel,
}

/// The form.
#[derive(Debug)]
pub(crate) struct ApiForm {
    /// The description.
    pub source: ApiSource,
    /// The addresses offered, best first.
    pub servers: Vec<String>,
    /// The address used.
    pub address: LineInput,
    /// The scope when the form opened (a warning, never a limit).
    scope: Option<ScopeView>,
}

impl ApiForm {
    /// The form over `source`, on its best address.
    pub(crate) fn new(source: ApiSource, scope: Option<ScopeView>) -> Self {
        let servers = source.servers();
        let address = field(servers.first().map_or("", String::as_str));
        Self {
            source,
            servers,
            address,
            scope,
        }
    }

    /// The offered address the field holds.
    pub(crate) fn picked(&self) -> Option<usize> {
        self.servers.iter().position(|s| s == self.address.text())
    }

    /// Why the address cannot be used yet.
    pub(crate) fn problem(&self) -> Option<String> {
        let t = self.address.text().trim();
        if t.is_empty() {
            return Some("Type the server's address".to_owned());
        }
        if t.contains('{') {
            return Some("Fill in the {variable} of the address".to_owned());
        }
        match api_server(t) {
            Ok(u) if u.host.is_empty() => Some("Add the host after https://".to_owned()),
            Ok(_) => None,
            Err(_) if t.starts_with("https:///") || t.starts_with("http:///") => {
                Some("The file names no host · add it after https://".to_owned())
            }
            Err(e) => Some(format!("Not a server address · {e}")),
        }
    }

    /// The line under the field: the problem, a scope warning, or what
    /// importing does. With whether it is bad or a warning.
    pub(crate) fn note(&self) -> (String, Tone) {
        if let Some(p) = self.problem() {
            return (p, Tone::Bad);
        }
        let status = self.scope.as_ref().filter(|s| !s.is_unconstrained());
        let warn = status.and_then(|s| {
            let u = api_server(self.address.text().trim()).ok()?;
            match s
                .scope()
                .url_status(&UrlParts::new(u.scheme, &u.host, u.port, "/"))
            {
                ScopeStatus::InScope => None,
                ScopeStatus::OutOfScope => Some("out of scope"),
                ScopeStatus::Excluded => Some("excluded from the scope"),
            }
        });
        match warn {
            Some(w) => (
                format!("! This address is {w} · importing does not change that"),
                Tone::Warn,
            ),
            None => (
                "Adds them to the Map as not seen yet · sends nothing".to_owned(),
                Tone::Plain,
            ),
        }
    }

    /// `Shop API 2.1 · OpenAPI 3.0.3 · 42 operations` (escaped).
    pub(crate) fn headline(&self) -> String {
        let d = &self.source.description;
        let name = columns::clean(format!("{} {}", d.title, d.version).trim());
        let name = if name.is_empty() {
            "(no title)".to_owned()
        } else {
            columns::fit(&name, 40)
        };
        format!(
            "{name} · {} · {}",
            columns::clean(&d.format),
            operations(d.operations.len())
        )
    }

    fn step(&mut self, down: bool) {
        let n = self.servers.len();
        if n == 0 {
            return;
        }
        let to = match (self.picked(), down) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, _) => 0,
        };
        self.pick(to);
    }

    fn pick(&mut self, i: usize) {
        if let Some(s) = self.servers.get(i) {
            self.address = field(s);
        }
    }

    /// Handles a key or click while open.
    pub(crate) fn handle(&mut self, action: &Action) -> FormOutcome {
        match action {
            Action::Target(TargetCmd::FormField(n)) => self.pick(usize::from(*n)),
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Up => self.step(false),
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Down => self.step(true),
            Action::ScrollUp => self.step(false),
            Action::ScrollDown => self.step(true),
            _ => match self.address.handle(action) {
                InputOutcome::Commit if self.problem().is_none() => {
                    return FormOutcome::Import(Box::new(ApiImport {
                        source: self.source.clone(),
                        server: self.address.text().trim().to_owned(),
                    }));
                }
                InputOutcome::Cancel => return FormOutcome::Cancel,
                InputOutcome::Commit | InputOutcome::Edited | InputOutcome::Ignored => {}
            },
        }
        FormOutcome::Open
    }
}

/// How a note is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// What happens.
    Plain,
    /// It works, but look.
    Warn,
    /// It cannot be used.
    Bad,
}

/// `1 operation`, `1,204 operations`.
pub(crate) fn operations(n: usize) -> String {
    let count = thousands(u64::try_from(n).unwrap_or(u64::MAX));
    format!("{count} operation{}", if n == 1 { "" } else { "s" })
}

/// What was left out, one short sentence each.
pub(crate) fn left_out(n: &Notes) -> Vec<String> {
    let many = |n: usize, one: &str, more: &str| {
        let count = thousands(u64::try_from(n).unwrap_or(u64::MAX));
        format!("{count} {}", if n == 1 { one } else { more })
    };
    let mut out = Vec::new();
    if n.remote_refs > 0 {
        out.push(format!(
            "{} to other files not fetched",
            many(n.remote_refs, "reference", "references")
        ));
    }
    if n.broken_refs > 0 {
        out.push(many(
            n.broken_refs,
            "reference points nowhere",
            "references point nowhere",
        ));
    }
    if n.over_cap > 0 {
        out.push(format!("{} over the limit", operations(n.over_cap)));
    }
    if n.items_left_out > 0 {
        out.push(many(n.items_left_out, "path not read", "paths not read"));
    }
    if n.long_paths > 0 {
        out.push(format!("{} with too long a path", operations(n.long_paths)));
    }
    if n.params_left_out > 0 {
        out.push(many(
            n.params_left_out,
            "parameter over the limit",
            "parameters over the limit",
        ));
    }
    if n.bodies_left_out > 0 {
        out.push(many(
            n.bodies_left_out,
            "example body is too long",
            "example bodies are too long",
        ));
    }
    if n.incomplete {
        out.push("some examples are incomplete".to_owned());
    }
    if n.unusable > 0 {
        out.push(format!("{} unusable or repeated", operations(n.unusable)));
    }
    if n.own_servers > 0 {
        out.push(format!(
            "{} with an address of their own use this one",
            operations(n.own_servers)
        ));
    }
    out
}

/// The address field on `s`, ready for what `s` lacks: the caret where the
/// host goes, or the first `{variable}` selected.
fn field(s: &str) -> LineInput {
    let mut f = LineInput::new(s);
    let chars = |to: usize| s.get(..to).map_or(0, |t| t.chars().count());
    if let Some(at) = s.find(":///") {
        f.set_caret(chars(at + 3));
    } else if let Some(from) = s.find('{') {
        let len = s.get(from..).and_then(|t| t.find('}'));
        if let Some(len) = len {
            f.select(chars(from), chars(from + len + 1));
        }
    }
    f
}

/// The window of address rows that shows the picked one.
fn window(f: &ApiForm) -> std::ops::Range<usize> {
    let n = f.servers.len();
    let top = f
        .picked()
        .map_or(0, |i| i.saturating_sub(ROWS - 1))
        .min(n.saturating_sub(ROWS));
    top..n.min(top + ROWS)
}

/// Draws the form.
pub(super) fn render(
    f: &ApiForm,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    let notes = left_out(&f.source.description.notes);
    let win = window(f);
    let shown = u16::try_from(win.len()).unwrap_or(0);
    let w = area.width.saturating_sub(2).min(MAX_WIDTH);
    let text_w = w.saturating_sub(6);
    let notes: Vec<String> = if notes.is_empty() {
        Vec::new()
    } else {
        super::render::wrap_rows(&format!("! {}", notes.join(" · ")), text_w, 2)
    };
    let extra = u16::try_from(notes.len()).unwrap_or(0);
    // Blank, headline, source, notes, blank, "Server address", rows, field,
    // note, blank, keys, blank, buttons.
    let rows = shown + extra + 11;
    let inner = modal_frame_w(TITLE, area, rows, MAX_WIDTH, frame, hits, theme);
    if inner.height < rows || inner.width < 30 {
        return;
    }
    let row = |i: u16| Rect::new(inner.x + 2, inner.y + i, inner.width.saturating_sub(4), 1);
    let mut line = |i: u16, text: &str, style: Style| {
        let r = row(i);
        let t = columns::fit(text, r.width);
        frame.render_widget(Paragraph::new(Span::styled(t, style)), r);
    };
    let plain = Style::default().fg(theme.text);
    line(1, &f.headline(), plain);
    line(
        2,
        &format!("from {}", columns::clean(&f.source.name)),
        theme.muted(),
    );
    let mut y = 3;
    for n in &notes {
        line(y, n, Style::default().fg(theme.warn));
        y += 1;
    }
    y += 1;
    line(y, "Server address", theme.muted());
    y += 1;
    let picked = f.picked();
    for i in win {
        let Some(s) = f.servers.get(i) else { continue };
        let r = row(y);
        y += 1;
        let on = picked == Some(i);
        let style = if on { theme.selected() } else { plain };
        let text = columns::fit(&columns::clean(s), r.width.saturating_sub(2));
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(if on { "▸ " } else { "  " }, style),
                Span::styled(text, style),
            ]))
            .style(style),
            r,
        );
        if let Ok(k) = u8::try_from(i) {
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Target(TargetCmd::FormField(k)))),
            );
        }
    }
    let r = row(y);
    let label_w: u16 = 6;
    frame.render_widget(Paragraph::new(Span::styled("Use ›", theme.accented())), r);
    let field = Rect {
        x: r.x + label_w,
        width: r.width.saturating_sub(label_w),
        ..r
    };
    input_line(
        &f.address,
        field,
        true,
        Some(PLACEHOLDER),
        frame,
        hits,
        theme,
    );
    let (text, tone) = f.note();
    let style = match tone {
        Tone::Plain => theme.muted(),
        Tone::Warn => Style::default().fg(theme.warn),
        Tone::Bad => Style::default().fg(theme.danger),
    };
    for (i, text, style) in [(y + 1, text.as_str(), style), (y + 3, KEYS, theme.muted())] {
        let r = row(i);
        let t = columns::fit(&columns::clean(text), r.width);
        frame.render_widget(Paragraph::new(Span::styled(t, style)), r);
    }
    buttons_with(
        &format!("Import {}", f.source.description.operations.len()),
        "Cancel",
        f.problem().is_none(),
        inner,
        inner.y + inner.height - 1,
        frame,
        hits,
        theme,
    );
}

/// The form's nodes under its dialog.
pub(super) fn nodes(
    f: &ApiForm,
    dialog: NodeSpec,
    focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let list_id = Ids::modal().child(&slot("servers"));
    let mut list = NodeSpec::new(
        slot("servers"),
        Role::ListBox,
        TreeText::hexe("Server addresses"),
    );
    for i in window(f) {
        let (Some(s), Ok(k)) = (f.servers.get(i), u8::try_from(i)) else {
            continue;
        };
        let key = owned(format!("server-{i}"));
        let pick = Action::Target(TargetCmd::FormField(k));
        let id = list_id.child(&key);
        let mut n = NodeSpec::new(
            key,
            Role::ListBoxOption,
            TreeText::target(columns::clean(s)),
        )
        .action(act(resolve, id, pick, ActionKind::Primary));
        if f.picked() == Some(i) {
            n = n.state(NodeState::SELECTED);
        }
        list = list.child(n);
    }
    let (note, tone) = f.note();
    let mut state = NodeState::FOCUSABLE;
    if focus {
        state |= NodeState::FOCUSED;
    }
    if tone == Tone::Bad {
        state |= NodeState::INVALID;
    }
    let field = NodeSpec::new(
        slot("address"),
        Role::Field(FieldKind::Text {
            max: hexe_core::assets::validate::MAX_URL,
            default: String::new(),
            hint: String::new(),
        }),
        TreeText::hexe("Server address"),
    )
    .value(TreeText::target(columns::clean(f.address.text())))
    .description(TreeText::hexe(note))
    .state(state);
    let mut out = dialog
        .child(NodeSpec::new(
            slot("description"),
            Role::Paragraph,
            TreeText::target(f.headline()),
        ))
        .child(NodeSpec::new(
            slot("source"),
            Role::Paragraph,
            TreeText::target(columns::clean(&f.source.name)),
        ));
    let left = left_out(&f.source.description.notes);
    if !left.is_empty() {
        out = out.child(NodeSpec::new(
            slot("left-out"),
            Role::Status,
            TreeText::hexe(left.join(" · ")),
        ));
    }
    out.child(list).child(field)
}
