//! Settings › Browser › Extensions (BX-E, `docs/ux/browser.md` "Your
//! extensions"): the user's unpacked extension folders, each turned on or
//! off for the open project.
//!
//! - The list is `[browser.extensions]` of `config.toml` (`name = "path"`),
//!   edited like the wordlists (§4.6): `+ add extension` asks a name, then
//!   the folder (Tab completes it); `Enter` edits a folder; removing writes
//!   the key away (and turns it off in the project).
//! - The box turns an entry on or off **for this project**
//!   (`project.toml [settings.browser] extensions`); turning one on allows
//!   its files as they are now on this machine (the box is the consent).
//! - Each row shows what the engine found in the folder
//!   ([`crate::engine::browser_ext::ExtReport`], inspected off the UI
//!   thread): version, permissions, a short hash, and whether this project
//!   may load it (`allowed`, `changed · allow again`, `not allowed on this
//!   machine`), or why it is refused (`refused · asks for proxy`).
//! - `[ Allow this project's extensions… ]` asks before allowing the ones
//!   that wait (`Not now` the default, an input grace).
//!
//! Extension names, folders and manifest text are someone else's (a
//! received project, a downloaded extension): escaped when drawn. None of
//! these commands is on the agent surface.

use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use super::actions::ButtonId;
use super::browser_ext_actions::BrowserExtCmd;
use super::model::Row;
use super::{Settings, SettingsApi, FIELDS};
use crate::action::Action;
use crate::config::schema::SectionId;
use crate::engine::browser_ext::{Allowed, ExtReport, ExtView};
use crate::hit::HitTarget;
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::{Handled, ToolCx};
use crate::ui::{ellipsize, width};

/// The list's heading under the Browser settings.
pub const HEADING: &str = "Extensions";
/// What the list is, under its heading.
pub const ABOUT: &str =
    "Unpacked extension folders · turned on per project · their traffic goes through HEXE";
/// The add row.
pub const ADD: &str = "+ add extension";
/// The allow button.
pub const ALLOW: &str = "[ Allow this project's extensions… ]";

/// What Settings knows about the extensions.
#[derive(Debug, Clone, Default)]
pub struct ExtState {
    /// The engine's last inspection.
    pub report: Option<Arc<ExtReport>>,
}

/// The rows under the Browser settings (see the module header).
pub(super) fn rows(t: &Settings, out: &mut Vec<Row>) {
    out.push(Row::Blank);
    out.push(Row::Heading(HEADING));
    out.push(Row::Note {
        text: ABOUT.to_owned(),
        warn: false,
    });
    let list = t.extensions();
    if list.is_empty() {
        out.push(Row::Note {
            text: "No extensions yet · + add extension names an unpacked folder".to_owned(),
            warn: false,
        });
    }
    for (name, _) in &list {
        out.push(Row::Extension(name.clone()));
    }
    if let Some(r) = &t.ext.report {
        for n in &r.unlisted {
            out.push(Row::Note {
                text: format!(
                    "! this project turns on {}, which is not in your list",
                    crate::ui::escape::escaped_text(n)
                ),
                warn: true,
            });
        }
        if r.views.iter().any(ExtView::waits) {
            out.push(Row::Button(ButtonId::AllowExtensions, ALLOW));
        }
    }
    out.push(Row::Button(ButtonId::AddExtension, ADD));
}

/// The status text of `v`, and whether it is a warning: for a row that is
/// on, whether this project may load it first (`allowed`, `! changed ·
/// allow again`, `! not allowed on this machine`), so a narrow row keeps
/// it; then version, permissions and a short hash.
pub fn status(v: &ExtView) -> (String, bool) {
    match &v.status {
        Err(why) => (
            format!(
                "! refused · {}",
                crate::ui::escape::escaped_text(&why.to_string())
            ),
            true,
        ),
        Ok(i) => {
            let m = &i.manifest;
            let short: String = i.hash.chars().take(8).collect();
            let facts = format!(
                "{} · {} · #{short}",
                crate::ui::escape::escaped_text(&m.version),
                crate::ui::escape::escaped_text(&m.permissions_line())
            );
            if !v.on {
                return (facts, false);
            }
            let state = match v.allowed {
                Allowed::Yes => "allowed",
                Allowed::Changed => "! changed · allow again",
                Allowed::New => "! not allowed on this machine",
            };
            (format!("{state} · {facts}"), v.allowed != Allowed::Yes)
        }
    }
}

/// Extension row `name`'s spans after the marker: the box (a click flips
/// it), the name, the status, the folder.
#[allow(clippy::too_many_arguments)] // the row painter's inputs
pub(super) fn row_spans(
    t: &Settings,
    name: &str,
    base: Style,
    label_w: u16,
    r: Rect,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    spans: &mut Vec<Span<'static>>,
) {
    let list = t.extensions();
    let Some(i) = list.iter().position(|(n, _)| n == name) else {
        return;
    };
    let path = list.get(i).map(|(_, p)| p.clone()).unwrap_or_default();
    let view = t.ext_view(name);
    let on = view.is_some_and(|v| v.on);
    hits.control(
        Rect::new(r.x + 3, r.y, 4, 1),
        HitTarget::Button(Box::new(Action::BrowserExt(BrowserExtCmd::ToggleAt(i)))),
    );
    spans.push(Span::styled(
        if on { "[x] " } else { "[ ] " },
        base.fg(theme.text),
    ));
    // The longest name, narrower on a narrow pane.
    let longest = list.iter().map(|(n, _)| width(n)).max().unwrap_or(8);
    let cap = if r.width < 90 { 14 } else { 20 };
    let name_w = longest.min(label_w).clamp(6, cap);
    let shown = crate::ui::escape::escaped_text(name);
    spans.push(Span::styled(
        format!("{:<w$}", ellipsize(&shown, name_w), w = usize::from(name_w)),
        base.fg(if on { theme.text } else { theme.text_muted }),
    ));
    spans.push(Span::styled("  ", base));
    let free = r.width.saturating_sub(3 + 4 + name_w + 2);
    // Editing the folder: the input in place of the status.
    if let Some((line, _)) = t.input_line(&format!("browser.extensions.{name}")) {
        super::render::push_input(spans, line, free.max(8), base, theme);
        return;
    }
    let (text, warn) = match view {
        Some(v) => status(v),
        None => ("checking…".to_owned(), false),
    };
    // The status first; the folder only where it still says something.
    let path_room = free.saturating_sub(width(&text) + 2);
    let text = ellipsize(&text, free.max(8));
    spans.push(Span::styled(
        text,
        if warn {
            base.fg(theme.warn)
        } else {
            base.patch(theme.muted())
        },
    ));
    if path_room >= 16 {
        spans.push(Span::styled("  ", base));
        spans.push(Span::styled(
            super::render::middle_cut(&crate::ui::escape::escaped_text(&path), path_room),
            base.patch(theme.muted()),
        ));
    }
}

/// Most extensions the question names.
const LISTED: usize = 4;

/// The question before `waiting` load (Settings' `Allow…` and the launch,
/// `docs/ux/browser.md`): what each is and asks for, `Not now` the
/// default; `arrived` adds an input grace (the launch asked, not the user's
/// own click on Allow).
pub fn consent_dialog(
    tool: crate::tools::ToolId,
    waiting: &[ExtView],
    arrived: bool,
) -> crate::dialog::Dialog {
    let n = waiting.len();
    let changed = waiting
        .iter()
        .filter(|v| v.allowed == Allowed::Changed)
        .count();
    let mut lines = vec![format!(
        "This project turns on {n} browser extension{} that {} not allowed on this machine{}. \
         Extensions run inside HEXE's browser and can read every page it opens:",
        if n == 1 { "" } else { "s" },
        if n == 1 { "is" } else { "are" },
        if changed > 0 {
            " (files changed since you allowed them, or a received project)"
        } else {
            " (a received or copied project)"
        },
    )];
    for v in waiting.iter().take(LISTED) {
        let (s, _) = status(v);
        lines.push(format!(
            "· {} · {} · {}",
            crate::ui::escape::escaped_text(&v.name),
            s,
            crate::ui::escape::escaped_text(&v.path)
        ));
    }
    if n > LISTED {
        lines.push(format!(
            "and {} more · Settings › Browser lists them",
            n - LISTED
        ));
    }
    lines.push(
        "An allowed extension loads until its files change. Not now: HEXE's browser opens \
         without them."
            .to_owned(),
    );
    let mut d = crate::dialog::Dialog::confirm(
        tool,
        "Allow this project's browser extensions?",
        Vec::new(),
        "Tab then Enter allows · Esc not now".to_owned(),
        "Allow",
        false,
    )
    .with_cancel("Not now")
    .sized_to_content();
    d.message = lines;
    d.paragraphs = true;
    d.accelerators = false;
    d.selected = crate::dialog::Button::Cancel;
    if arrived {
        d.grace = std::time::Duration::from_millis(600);
    }
    d
}

impl Settings {
    /// The `[browser.extensions]` entries in the file (name, path), by
    /// name.
    pub fn extensions(&self) -> Vec<(String, String)> {
        super::map_entries(&self.file.user, &super::EXTENSIONS)
    }

    /// The catalogue as the engine reads it (`~` expanded), from the last
    /// loaded config.
    pub(super) fn ext_catalogue(&self) -> Vec<(String, String)> {
        self.config
            .as_ref()
            .map(|c| c.settings.browser.to_core().user_extensions)
            .unwrap_or_default()
    }

    /// The engine's view of extension `name`.
    pub fn ext_view(&self, name: &str) -> Option<&ExtView> {
        self.ext
            .report
            .as_ref()
            .and_then(|r| r.views.iter().find(|v| v.name == name))
    }

    /// Asks the engine to inspect the list again.
    pub(super) fn ext_refresh(&self, api: Option<&dyn SettingsApi>) {
        if let Some(api) = api {
            api.browser_ext_inspect(self.ext_catalogue());
        }
    }

    /// The selected extension row's name.
    pub(super) fn selected_extension(&self) -> Option<String> {
        match self.selected() {
            Some(Row::Extension(n)) => Some(n),
            _ => None,
        }
    }

    /// Goes to Settings › Browser, on the extension list.
    fn ext_open(&mut self, api: Option<&dyn SettingsApi>) {
        self.open_section(SectionId::Browser, api);
        self.panes.set_focus(FIELDS);
        if self.selected_extension().is_some() {
            return;
        }
        let rows = self.rows(SectionId::Browser);
        let at = rows
            .iter()
            .position(|r| matches!(r, Row::Extension(_)))
            .or_else(|| {
                rows.iter()
                    .position(|r| matches!(r, Row::Button(ButtonId::AddExtension, _)))
            });
        if let Some(n) = at {
            self.select_row(n);
        }
    }

    /// An extension command (the palette, a click, a key).
    pub(super) fn ext_command(
        &mut self,
        cmd: BrowserExtCmd,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        match cmd {
            BrowserExtCmd::Open => self.ext_open(api),
            BrowserExtCmd::Add => {
                self.ext_open(api);
                // On the add row, so the footer follows its steps.
                if let Some(n) = self
                    .rows(SectionId::Browser)
                    .iter()
                    .position(|r| matches!(r, Row::Button(ButtonId::AddExtension, _)))
                {
                    self.select_row(n);
                }
                self.open_map_input(true, true, cx);
            }
            BrowserExtCmd::Allow => {
                self.ext_open(api);
                self.ext_consent(api, cx);
            }
            BrowserExtCmd::Toggle | BrowserExtCmd::Remove => {
                let Some(name) = self
                    .selected_extension()
                    .filter(|_| self.section == SectionId::Browser)
                else {
                    self.ext_open(api);
                    cx.toast("Select an extension, then run it again", ToastLevel::Info);
                    return Handled::Yes;
                };
                if cmd == BrowserExtCmd::Toggle {
                    self.ext_toggle(&name, api, cx);
                } else {
                    self.ext_remove(api, cx);
                }
            }
            BrowserExtCmd::ToggleAt(i) => {
                let Some((name, _)) = self.extensions().into_iter().nth(i) else {
                    return Handled::Yes;
                };
                self.panes.set_focus(FIELDS);
                if let Some(n) = self
                    .rows(SectionId::Browser)
                    .iter()
                    .position(|r| *r == Row::Extension(name.clone()))
                {
                    self.select_row(n);
                }
                self.ext_toggle(&name, api, cx);
            }
        }
        Handled::Yes
    }

    /// Turns extension `name` on or off for the project.
    pub(super) fn ext_toggle(
        &mut self,
        name: &str,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast("The engine is not running", ToastLevel::Warn);
            return;
        };
        if !self.ext_catalogue().iter().any(|(n, _)| n == name) {
            cx.toast(
                "Saving the list first · try again in a moment",
                ToastLevel::Info,
            );
            return;
        }
        let on = !self.ext_view(name).is_some_and(|v| v.on);
        api.browser_ext_set(self.ext_catalogue(), name.to_owned(), on);
        cx.toast(
            ellipsize(
                &format!(
                    "{} {} for this project · next launch",
                    crate::ui::escape::escaped_text(name),
                    if on { "on" } else { "off" }
                ),
                60,
            ),
            ToastLevel::Info,
        );
    }

    /// Removes `name` from the list (a config write, undoable) and turns
    /// it off in the project.
    pub(super) fn ext_remove(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        // The reset of an extension row turns it off in the project too.
        self.reset(api, cx);
    }

    /// Asks to allow the extensions that wait.
    pub(super) fn ext_consent(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let waiting: Vec<ExtView> = self
            .ext
            .report
            .as_ref()
            .map(|r| r.views.iter().filter(|v| v.waits()).cloned().collect())
            .unwrap_or_default();
        if waiting.is_empty() {
            self.ext_refresh(api);
            cx.toast("No extension of this project waits", ToastLevel::Info);
            return;
        }
        let d = consent_dialog(crate::tools::ToolId::Settings, &waiting, false);
        self.questions.ask(
            &d,
            super::Pending::AllowExtensions(
                waiting
                    .iter()
                    .map(|v| (v.name.clone(), v.fingerprint.clone()))
                    .collect(),
            ),
        );
        cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
    }

    /// The answer to [`Self::ext_consent`].
    pub(super) fn ext_consent_answer(
        &mut self,
        allow: bool,
        items: Vec<(String, String)>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        if !allow {
            cx.toast(
                "Extensions stay off · HEXE's browser opens without them",
                ToastLevel::Info,
            );
            return;
        }
        let Some(api) = api else {
            cx.toast("The engine is not running", ToastLevel::Warn);
            return;
        };
        let n = items.len();
        api.browser_ext_allow(self.ext_catalogue(), items);
        cx.toast(
            format!(
                "{n} extension{} allowed on this machine · next launch",
                if n == 1 { "" } else { "s" }
            ),
            ToastLevel::Info,
        );
    }
}
