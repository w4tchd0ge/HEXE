//! Drawing the Settings tool (J5, `docs/ux/settings.md` §3, §4, §8): the
//! Sections list, the rows of the selected section with their widgets,
//! the banners and the doc footer. Pure: it reads the tool and records hit
//! regions and the row areas ([`LayoutNote::Area`]).

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::{ButtonId, SettingsCmd};
use super::model::{self, Row, Val};
use super::{guard_copy, guard_trips, Settings, FIELDS, SECTIONS};
use crate::action::Action;
use crate::config::schema::{self, Applies, Kind, SectionId, Setting};
use crate::engine::PathKind;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::target::scope::CompletionNote;
use crate::tools::{deck, pane_block, RenderCx, STACK_BELOW};
use crate::ui::{ellipsize, width, word_wrap};

/// Width from which every row gets a doc column (§3.2).
pub const DOC_COLUMN_FROM: u16 = 140;

/// The privacy paragraph pinned above the Oracle keys (§11.2).
pub const PRIVACY: &str = "Whoever runs the server sees every hit on your payloads: the IP \
                           addresses of the systems you test and of their DNS resolvers, and \
                           full HTTP requests and SMTP sessions. Test only systems you are \
                           authorised to test.";

/// One line of the Settings pane.
#[derive(Debug, Clone, PartialEq)]
pub struct LineSpec {
    /// The row it belongs to (index into the section's rows).
    pub row: Option<usize>,
    /// What it shows.
    pub kind: LineKind,
}

/// What a line shows.
#[derive(Debug, Clone, PartialEq)]
pub enum LineKind {
    /// The row itself.
    Row,
    /// The names the last Tab found for the wordlist path typed in this
    /// row (K4): each a click target, or the "nothing matches" line.
    Names(CompletionNote),
    /// A message under its row (`danger` when `error`, else `warn`).
    Sub {
        /// The text.
        text: String,
        /// Drawn in `danger`.
        error: bool,
    },
}

/// The rows of `section`.
pub fn rows(t: &Settings, section: SectionId) -> Vec<Row> {
    let mut out = Vec::new();
    match section {
        SectionId::Problems => {
            out.extend((0..t.problems().len()).map(Row::Problem));
        }
        s if s.editable() => {
            for setting in t.plugins.registry.rows(s) {
                if let Some(h) = setting.heading {
                    out.push(Row::Blank);
                    out.push(Row::Heading(h));
                }
                if super::upstream::is_rules(setting) {
                    continue;
                }
                out.push(Row::Setting(setting));
                // Q9 §6.4: the step itself, under its two rows (the mouse
                // path to `terminal.choose`).
                if s == SectionId::Display && setting.key == "multiplexer" {
                    out.push(Row::Button(ButtonId::ChooseTerminal, CHOOSE_TERMINAL));
                }
                // `onboarding.md` §7: palette and accent together, with the
                // live preview, under the Accent row.
                if s == SectionId::Display && setting.key == "accent" {
                    out.push(Row::Button(ButtonId::ChooseColours, CHOOSE_COLOURS));
                }
                // FIRSTRUN: the card itself, under the row that says it was
                // seen.
                if s == SectionId::Startup && setting.key == "setup_seen" {
                    out.push(Row::Button(ButtonId::OpenSetup, OPEN_SETUP));
                }
                // AP6 §7: the key itself lives in the keychain, under the
                // row that says whether to send one.
                if s == SectionId::Apprentice && setting.key == "use_api_key" {
                    out.push(Row::ApiKey);
                }
                // Playtest #9: set the model up from here (either order,
                // a test that lists the server's models).
                if s == SectionId::Apprentice && setting.key == "model" {
                    super::model_setup::after_model_rows(t, &mut out);
                }
            }
            // Q8 (`tour.md` §16): the tips with their boxes, then the
            // tutorial's buttons, under `[tutorial] mode`.
            if s == SectionId::Tutorial {
                tutorial_rows(t, &mut out);
            }
            // Playtest #9: Start / Stop without the palette.
            if s == SectionId::Apprentice {
                super::model_setup::server_rows(&mut out);
            }
            let unknown: Vec<usize> = t
                .file
                .unknown
                .iter()
                .enumerate()
                .filter(|(_, u)| u.section == s)
                .map(|(i, _)| i)
                .collect();
            if !unknown.is_empty() {
                out.push(Row::Blank);
                out.extend(unknown.into_iter().map(Row::Unknown));
            }
            // MR: the proxy's match-and-replace rules, under its settings.
            if s == SectionId::Proxy {
                super::rules_ui::rows(t, &mut out);
            }
            if s == SectionId::UpstreamProxy {
                super::upstream::rows(t, &mut out);
            }
            // BX-E: the user's extensions, under the browser's settings.
            if s == SectionId::Browser {
                super::browser_ext::rows(t, &mut out);
            }
        }
        SectionId::Editors => editors_rows(t, &mut out),
        SectionId::Wordlists => wordlist_rows(t, &mut out),
        SectionId::Tools => tool_rows(t, &mut out),
        SectionId::Actions => action_rows(t, &mut out),
        SectionId::Project => project_rows(t, &mut out),
        SectionId::Keymap => super::keys_render::rows(t, &mut out),
        _ => file_rows(t, &mut out),
    }
    out
}

/// Settings › Tutorial's rows besides the mode (Q8).
fn tutorial_rows(t: &Settings, out: &mut Vec<Row>) {
    out.push(Row::Blank);
    out.push(Row::Heading("Live tips"));
    out.push(Row::Button(ButtonId::AllTips, "All tips"));
    out.extend((0..t.tutorial_rows.tips.len()).map(Row::Tip));
    out.push(Row::Blank);
    out.push(Row::Button(
        ButtonId::StartTutorial,
        "[ Start the tutorial ]",
    ));
    out.push(Row::Button(
        ButtonId::OpenExample,
        "[ Open example project ]",
    ));
    out.push(Row::Button(ButtonId::Practice, "[ Practice tasks ]"));
    out.push(Row::Button(
        ButtonId::ResetTutorial,
        "[ Reset tutorial progress ]",
    ));
}

fn entry(label: impl Into<String>, value: impl Into<String>) -> Row {
    let value = value.into();
    Row::Entry {
        label: label.into(),
        copy: value.clone(),
        value: model::escape(&value),
    }
}

fn note(text: impl Into<String>) -> Row {
    Row::Note {
        text: text.into(),
        warn: false,
    }
}

fn warn(text: impl Into<String>) -> Row {
    Row::Note {
        text: text.into(),
        warn: true,
    }
}

fn editors_rows(t: &Settings, out: &mut Vec<Row>) {
    let table = t.file.user.get("editors").and_then(toml::Value::as_table);
    match table {
        Some(table) if !table.is_empty() => {
            for (k, v) in table {
                out.push(entry(
                    k.clone(),
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                ));
            }
        }
        _ => out.push(entry("default", "builtin")),
    }
    out.push(Row::Blank);
    out.push(note("Edit [editors] in config.toml"));
}

/// Display's button to the "Your terminal" step (Q9).
pub const CHOOSE_TERMINAL: &str = "[ Choose your terminal… ]";

/// Startup's button to the "Your setup" card (FIRSTRUN).
pub const OPEN_SETUP: &str = "[ Your setup… ]";

/// Display's button to the "Your colours" card.
pub const CHOOSE_COLOURS: &str = "[ Choose your colours… ]";

/// The add row of Wordlists (§4.6).
pub const ADD_WORDLIST: &str = "+ add wordlist";

fn wordlist_rows(t: &Settings, out: &mut Vec<Row>) {
    let lists = t.wordlists();
    if lists.is_empty() {
        out.push(note("No wordlists yet"));
        out.push(note(
            "+ add wordlist names one · service actions use {wordlist}",
        ));
        out.push(Row::Blank);
    }
    for (name, _) in lists {
        out.push(Row::Wordlist(name));
    }
    out.push(Row::Button(ButtonId::AddWordlist, ADD_WORDLIST));
}

fn tool_rows(t: &Settings, out: &mut Vec<Row>) {
    let Some(c) = &t.config else { return };
    if c.settings.tools.is_empty() {
        out.push(note("No custom tools"));
        out.push(note("Add a [tools.<id>] table to config.toml"));
    }
    for (id, tool) in &c.settings.tools {
        let args = tool.args.join(" ");
        out.push(entry(id.clone(), format!("{} {args}", tool.binary)));
    }
    for w in &c.warnings {
        if w.message.starts_with("[tools]") {
            out.push(warn(w.message.clone()));
        }
    }
}

fn action_rows(t: &Settings, out: &mut Vec<Row>) {
    let Some(c) = &t.config else { return };
    let (mine, builtin): (Vec<_>, Vec<_>) = c
        .actions
        .actions()
        .iter()
        .partition(|a| a.origin == hexe_core::actions::ActionOrigin::User);
    if mine.is_empty() {
        out.push(note("No actions of yours"));
    }
    for a in &mine {
        out.push(entry(
            a.id.clone(),
            format!("{} · {}", a.label, a.class.as_str()),
        ));
    }
    out.push(Row::Blank);
    out.push(note(format!(
        "{} built-in actions · add your own with [[actions]]",
        builtin.len()
    )));
}

fn project_rows(t: &Settings, out: &mut Vec<Row>) {
    let (name, dir) = &t.project;
    if name.is_empty() {
        out.push(note("No project settings"));
        out.push(note("Trusted actions and overrides appear here"));
        return;
    }
    out.push(entry("Project", format!("◆ {name}")));
    if let Some(d) = dir {
        out.push(entry(
            "Directory",
            d.join("project.toml").display().to_string(),
        ));
    }
    out.push(Row::Blank);
    out.push(note("Project settings are read-only here"));
}

fn file_rows(t: &Settings, out: &mut Vec<Row>) {
    let Some(c) = &t.config else {
        out.push(note("No config loaded yet"));
        return;
    };
    out.push(entry("Directory", c.dir.display().to_string()));
    out.push(Row::Button(ButtonId::CopyDir, "[ Copy path ]"));
    out.push(Row::Blank);
    for f in crate::config::FILES {
        let state = if c.present.contains(&f) {
            "present"
        } else {
            "absent"
        };
        out.push(entry(f, state));
    }
    out.push(Row::Button(ButtonId::CopyFile, "[ Copy config.toml path ]"));
    out.push(Row::Blank);
    let project = if t.project.0.is_empty() {
        String::new()
    } else {
        format!(" › ◆ project {} (read-only)", t.project.0)
    };
    out.push(entry("Layers", format!("built-in › config.toml{project}")));
    let last = match &t.failure {
        Some(_) => "failed · see Problems".to_owned(),
        None => "ok".to_owned(),
    };
    out.push(entry("Last reload", last));
}

/// The loader warning about `setting`'s value, if any (shown under it).
fn value_warning(t: &Settings, setting: &Setting) -> Option<String> {
    let c = t.config.as_ref()?;
    let table = format!("[{}] ", setting.path.join("."));
    let leaf = setting
        .path
        .get(1..)
        .map(|p| p.join("."))
        .unwrap_or_default();
    let key = if leaf.is_empty() {
        setting.key.to_owned()
    } else {
        format!("{leaf}.{}", setting.key)
    };
    let render_key = format!("[render] {key} ");
    c.warnings
        .iter()
        .find(|w| {
            (w.message.starts_with(&table) && w.message[table.len()..].starts_with(setting.key))
                || w.message.starts_with(&render_key)
        })
        .map(|w| model::inline_message(&w.message))
}

/// The lines of `section`: each row, then the messages under it.
pub fn lines(t: &Settings, section: SectionId) -> Vec<LineSpec> {
    // PC2: a plugin section's lines are its fields'.
    if let Some(sec) = t.plugin_section() {
        return super::plugin_render::lines(t, sec);
    }
    let mut out = Vec::new();
    let broken = t.broken_key();
    for (i, row) in rows(t, section).into_iter().enumerate() {
        out.push(LineSpec {
            row: Some(i),
            kind: LineKind::Row,
        });
        let sub = |text: String, error: bool| LineSpec {
            row: Some(i),
            kind: LineKind::Sub { text, error },
        };
        match &row {
            Row::Binding(b) => {
                if let Some(kr) = t.keys.rows.get(*b) {
                    if let Some(e) = t.row_error(&Settings::binding_dotted(kr)) {
                        out.push(sub(format!("  ✗ {e}"), true));
                    }
                }
                continue;
            }
            Row::Wordlist(name) => {
                if let Some((_, error)) = t.input_line(&format!("wordlists.{name}")) {
                    if let Some(note) = t.path_candidates() {
                        out.push(LineSpec {
                            row: Some(i),
                            kind: LineKind::Names(note.clone()),
                        });
                    }
                    if let Some(e) = error {
                        out.push(sub(format!("  {e}"), true));
                    }
                }
                continue;
            }
            Row::UpstreamRule(_) | Row::Button(ButtonId::AddUpstreamRule, _) => {
                let n = match &row {
                    Row::UpstreamRule(n) => *n,
                    _ => t.rule_views().len(),
                };
                if let Some(e) = t.rule_problem(n) {
                    out.push(sub(format!("     {e}"), true));
                }
                continue;
            }
            Row::Extension(name) => {
                if let Some((_, error)) = t.input_line(&format!("browser.extensions.{name}")) {
                    if let Some(note) = t.path_candidates() {
                        out.push(LineSpec {
                            row: Some(i),
                            kind: LineKind::Names(note.clone()),
                        });
                    }
                    if let Some(e) = error {
                        out.push(sub(format!("  {e}"), true));
                    }
                }
                continue;
            }
            Row::Button(ButtonId::AddExtension, _) => {
                if let Some((_, _, error)) = t.adding_extension() {
                    if let Some(note) = t.path_candidates() {
                        out.push(LineSpec {
                            row: Some(i),
                            kind: LineKind::Names(note.clone()),
                        });
                    }
                    if let Some(e) = error {
                        out.push(sub(format!("  {e}"), true));
                    }
                }
                continue;
            }
            Row::Button(ButtonId::AddWordlist, _) => {
                if let Some((_, _, error)) = t.adding_wordlist() {
                    if let Some(note) = t.path_candidates() {
                        out.push(LineSpec {
                            row: Some(i),
                            kind: LineKind::Names(note.clone()),
                        });
                    }
                    if let Some(e) = error {
                        out.push(sub(format!("  {e}"), true));
                    }
                }
                continue;
            }
            _ => {}
        }
        let Row::Setting(s) = row else { continue };
        let dotted = s.dotted();
        if let Some(input) = t.input_for(&dotted) {
            if let Some(e) = &input.error {
                out.push(sub(format!("  {e}"), true));
            }
            if let Some(now) = &input.conflict {
                let theirs = now
                    .as_deref()
                    .map_or_else(|| "the default".to_owned(), shown_raw(s));
                out.push(sub(
                    format!("! Changed in config.toml to {theirs} meanwhile"),
                    false,
                ));
                let mine = if s.kind == Kind::Secret {
                    "yours".to_owned()
                } else {
                    model::escape(input.line.text())
                };
                out.push(sub(
                    format!("  Enter overwrites with {mine} · Esc keeps {theirs}"),
                    false,
                ));
            }
            continue;
        }
        if broken.as_deref() == Some(dotted.as_str()) {
            if let Some(f) = &t.failure {
                if let crate::config::ConfigError::Parse { message, .. } = &f.error {
                    out.push(sub(format!("  {message}"), true));
                }
            }
        } else if let Some(w) = value_warning(t, s) {
            out.push(sub(format!("  {w}"), false));
        }
        if let Some(e) = t.row_error(&dotted) {
            out.push(sub(format!("  ✗ {e}"), true));
        }
        if let Some(w) = cross_field(t, s) {
            out.push(sub(format!("  ! {w}"), false));
        }
    }
    out
}

/// A raw value as the conflict block names it (`5`, `"dark"` → `dark`).
fn shown_raw(s: &Setting) -> impl Fn(&str) -> String + '_ {
    move |raw: &str| {
        if s.kind == Kind::Secret {
            return "another token".to_owned();
        }
        let raw = super::upstream::shown_text(s, raw);
        match Val::parse(&raw) {
            Val::Str(v) => model::escape(&v),
            _ => model::escape(&raw),
        }
    }
}

/// §5.3: a combination the loader accepts but the feature cannot use.
fn cross_field(t: &Settings, s: &Setting) -> Option<&'static str> {
    if !s.is(&["oracle"], "server_url") {
        return None;
    }
    let backend = schema::find(&["oracle"], "backend")?;
    let interactsh = t.canonical(backend).as_deref() == Some("interactsh");
    match t.value(s).0 {
        None if interactsh => Some("interactsh needs a server URL"),
        Some(Val::Str(u)) if hexe_core::oast::interactsh::normalize_server_url(&u).is_none() => {
            Some("not a valid server URL")
        }
        _ => None,
    }
}

/// Draws the tool.
/// Layout-note slot of the whole Settings area (ST5: where the frame's
/// buttons are collected for the next tree).
pub(super) const TREE_AREA: usize = 900;

pub fn render(
    t: &Settings,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let deck = area.width < STACK_BELOW;
    let mut rects = crate::tools::ToolView::pane_rects(t, area);
    if !deck {
        cx.theme.shell.geometry().carve_cols(&mut rects);
        crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
    }
    let focus = t.focus();
    let title = fields_title(t);
    // ST5: the frame's tree; every pane, row and button below is placed
    // as its node (`tree.rs`), and the buttons the frame draws in `area`
    // become the next tree's controls (`Settings::on_layout`).
    hits.note(index, TREE_AREA, LayoutNote::Area(area));
    let nodes = super::tree::build(t, cx.show_focus).nodes();
    let hits = &mut super::tree::Hits {
        map: hits,
        nodes: &nodes,
        rows: Vec::new(),
    };
    for (pane, rect) in rects.iter().copied().enumerate() {
        if rect.width == 0 || rect.height == 0 {
            continue;
        }
        let focused = cx.show_focus && focus == pane;
        // The pane first: the deck titles pushed by its block sit on top.
        hits.node(
            rect,
            super::tree::Ids::pane(pane),
            HitTarget::Pane { tool: index, pane },
        );
        let block = if deck {
            let titles = [
                deck::Title {
                    pane: SECTIONS,
                    full: "Sections".to_owned(),
                    short: "Sections".to_owned(),
                },
                deck::Title {
                    pane: FIELDS,
                    full: match t.plugin_section() {
                        Some(sec) => format!(
                            "Settings · {} {}",
                            crate::ui::kit::form::PLUGIN_MARK,
                            super::plugin_render::name(sec, 24)
                        ),
                        None => format!("Settings · {}", t.section.title()),
                    },
                    short: "Settings".to_owned(),
                },
            ];
            deck::block(&titles, pane, focused, rect, hits, cx.theme, |m| {
                Action::Settings(SettingsCmd::ShowPane(m))
            })
        } else if pane == SECTIONS {
            pane_block("Sections", focused, cx.theme)
        } else {
            pane_block(&title, focused, cx.theme)
        };
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if pane == SECTIONS {
            render_sections(t, index, inner, focused, deck, frame, hits, cx);
            if deck {
                // Full width: the bar has its track and the rule its cue.
                let total = t.section_list().len();
                let top = t.sec_scroll.min(total);
                let below = total
                    .saturating_sub(top)
                    .saturating_sub(usize::from(inner.height));
                scroll_cue(rect, top, below, frame, cx.theme);
            }
            // QA A3: beside the divider the bar is the cue, no `↓ N`.
        } else {
            let (above, below) = render_fields(t, index, inner, focused, deck, frame, hits, cx);
            scroll_cue(rect, above, below, frame, cx.theme);
        }
    }
    // PC2 §18.4: the list and map editor, over the Settings pane.
    if t.plugins.editor.is_some() {
        if let Some(pane) = rects.get(FIELDS) {
            super::plugin_render::draw_editor(t, *pane, frame, hits, cx.theme);
        }
    }
    // MR: the rule form, over the Settings area.
    if let Some(f) = &t.rules.form {
        super::rules_form::draw(f, area, frame, hits, cx.theme);
    }
}

/// U2 (ST0): what a pane's list hides, on its header rule, right-aligned
/// in the rule's free run and muted: `↑ N above · ↓ N more`, else
/// `↓ N more`, else the short `↑ N ↓ N` / `↓ N` (the narrow Sections
/// pane), else nothing (never over the title, never cut). Plain glyphs:
/// `^` and `v`.
fn scroll_cue(rect: Rect, above: usize, below: usize, frame: &mut Frame, theme: &Theme) {
    use crate::shell::glyphs::Glyph;
    let g = theme.glyphs;
    let down = (below > 0).then(|| format!("{} {below} more", g.glyph(Glyph::MoreBelow)));
    let up = (above > 0).then(|| format!("{} {above} above", g.glyph(Glyph::MoreAbove)));
    let room = crate::tools::border::rule_room(rect, frame.buffer_mut());
    let both = match (&up, &down) {
        (Some(u), Some(d)) => Some(format!("{u} · {d}")),
        _ => None,
    };
    let short_down = (below > 0).then(|| format!("{} {below}", g.glyph(Glyph::MoreBelow)));
    let short_up = (above > 0).then(|| format!("{} {above}", g.glyph(Glyph::MoreAbove)));
    let short_both = match (&short_up, &short_down) {
        (Some(u), Some(d)) => Some(format!("{u} {d}")),
        _ => None,
    };
    let Some(text) = [both, down, up, short_both, short_down, short_up]
        .into_iter()
        .flatten()
        .find(|t| width(t) <= room)
    else {
        return;
    };
    crate::tools::border::draw_in_rule(
        &Line::styled(text, theme.muted()),
        rect,
        frame.buffer_mut(),
    );
}

/// `Mouse · [mouse]` plus `· restart` / `· read-only`.
pub(super) fn fields_title(t: &Settings) -> String {
    if let Some(sec) = t.plugin_section() {
        return super::plugin_render::title(t, sec);
    }
    if t.section == SectionId::Keymap {
        let mut s = format!("Keymap · {}", crate::config::KEYMAP_FILE);
        if let Some(why) = t.read_only_reason_for(crate::config::edit::ConfigFile::Keymap) {
            s.push_str(&format!(" · read-only ({why})"));
        } else if t.read_only.as_deref() == Some(crate::config::edit::READ_ONLY_KEYMAP) {
            s.push_str(" · read-only");
        } else if let Some(r) = t
            .read_only
            .as_deref()
            .filter(|r| *r != crate::config::edit::READ_ONLY_FILE)
        {
            s.push_str(&format!(" · read-only ({r})"));
        }
        return s;
    }
    let mut s = t.section.title().to_owned();
    if let Some(table) = t.section.table() {
        s.push_str(" · ");
        s.push_str(table);
    }
    if t.section.restart() {
        s.push_str(" · restart");
    }
    let listed_read_only = !t.section.editable()
        && t.section != SectionId::Problems
        && t.section != SectionId::Wordlists;
    if listed_read_only || t.file.unparseable.is_some() {
        s.push_str(" · read-only");
    } else if t.read_only.as_deref() == Some(crate::config::edit::READ_ONLY_FILE) {
        // The file itself is locked: its reason would repeat the title.
        s.push_str(" · read-only");
    } else if let Some(r) = t
        .read_only
        .as_deref()
        .filter(|r| *r != crate::config::edit::READ_ONLY_KEYMAP)
    {
        s.push_str(&format!(" · read-only ({r})"));
    }
    s
}

/// The count after a section name (`•2`, `3`).
fn section_count(t: &Settings, s: SectionId) -> String {
    let n = match s {
        SectionId::Problems => t.problems().len(),
        SectionId::Wordlists => t.config.as_ref().map_or(0, |c| c.settings.wordlists.len()),
        SectionId::Keymap => t.keys.user.len(),
        SectionId::Tools => t.config.as_ref().map_or(0, |c| c.settings.tools.len()),
        SectionId::Actions => t.config.as_ref().map_or(0, |c| {
            c.actions
                .actions()
                .iter()
                .filter(|a| a.origin == hexe_core::actions::ActionOrigin::User)
                .count()
        }),
        s if s.editable() => t
            .plugins
            .registry
            .rows(s)
            .filter(|x| t.current_raw(x).is_some())
            .count(),
        _ => 0,
    };
    match (n, s) {
        (0, _) => String::new(),
        (n, s) if s.editable() || s == SectionId::Keymap => format!("•{n}"),
        (n, _) => n.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_sections(
    t: &Settings,
    index: TabId,
    inner: Rect,
    focused: bool,
    deck: bool,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    cx: &RenderCx,
) {
    use crate::ui::quick_menu::{lead_label, letter_style, lettered};
    let theme = cx.theme;
    hits.note(index, SECTIONS, LayoutNote::Area(inner));
    use super::plugin::SectionRow;
    let list = t.section_list();
    // Second-level letters (shell.md L19): each row's key, highlighted
    // only while the list has focus (the keys are live only then).
    let keys = t.section_keys(cx.labels.keymap);
    let h = usize::from(inner.height);
    let problems = t.problems();
    let worst_error = problems.iter().any(|p| p.error);
    for (n, entry) in list.iter().enumerate().skip(t.sec_scroll).take(h) {
        let y = inner.y + u16::try_from(n - t.sec_scroll).unwrap_or(0);
        let row = Rect::new(inner.x, y, inner.width, 1);
        let s = match entry {
            SectionRow::Builtin(s) => s,
            // PC2 §18.1: the heading (not a target), then plugin rows.
            SectionRow::PluginsRule => {
                super::plugin_render::heading(row, frame, theme);
                continue;
            }
            SectionRow::Plugin(key) => {
                if let Some(sec) = t.plugins.registry.plugin(key) {
                    let selected = t.plugins.selected.as_deref() == Some(key.as_str());
                    super::plugin_render::section_row(t, sec, selected, focused, row, frame, theme);
                    hits.node(
                        row,
                        super::tree::Ids::section(n),
                        HitTarget::Row {
                            tool: index,
                            pane: SECTIONS,
                            row: u64::try_from(n).unwrap_or(u64::MAX),
                        },
                    );
                }
                continue;
            }
            SectionRow::ReadOnlyRule => {
                let w = usize::from(inner.width.saturating_sub(2));
                let label = " read-only ";
                let side = w.saturating_sub(label.chars().count()) / 2;
                let text = format!(
                    " {}{label}{}",
                    "─".repeat(side.min(2)),
                    "─".repeat(side.min(2))
                );
                frame.render_widget(
                    Paragraph::new(Line::styled(text, Style::default().fg(theme.border))),
                    row,
                );
                continue;
            }
        };
        let selected = *s == t.section && t.plugins.selected.is_none();
        let count = section_count(t, *s);
        let count_style = match s {
            SectionId::Problems if worst_error => Style::default().fg(theme.danger),
            SectionId::Problems => Style::default().fg(theme.warn),
            _ => theme.muted(),
        };
        let restart = t
            .plugins
            .registry
            .rows(*s)
            .any(|x| t.restart_pending(&x.dotted()));
        let mut name = s.title().to_owned();
        if restart {
            name.push_str(" ↻");
        }
        let marker = match (selected, *s == SectionId::Problems) {
            (true, _) => "▸",
            (false, true) => "!",
            _ => " ",
        };
        let key = keys.iter().find(|(x, _)| x == s).and_then(|(_, k)| *k);
        // A key that is not a letter of the name: a key cell before it.
        // Unfocused the cell stays, blank (no key that would not work is
        // drawn), so no name moves when the list gains or loses focus.
        let lead = key.and_then(|k| lead_label(s.title(), &k, cx.labels.labels));
        let lead_w = lead.as_deref().map_or(0, |l| width(l).saturating_add(1));
        let gap = if count.is_empty() { 1 } else { 2 };
        let room = inner.width.saturating_sub(3 + lead_w + width(&count) + gap);
        let name = ellipsize(&name, room);
        let pad = inner
            .width
            .saturating_sub(3 + lead_w + width(&name) + width(&count) + 1);
        let base = if selected && focused {
            theme.selected()
        } else {
            theme.base()
        };
        let name_style = if *s == SectionId::Problems {
            base.patch(count_style)
        } else {
            base.fg(theme.text)
        };
        let marker_style = if selected {
            base.patch(theme.accented())
        } else {
            base.patch(count_style)
        };
        let mark = letter_style(name_style, theme, selected && focused, true);
        let mut spans = vec![
            Span::styled(" ", base),
            Span::styled(marker, marker_style),
            Span::styled(" ", base),
        ];
        if let Some(l) = &lead {
            if focused {
                spans.push(Span::styled(
                    l.clone(),
                    letter_style(base, theme, selected, true),
                ));
            } else {
                spans.push(Span::styled(" ".repeat(width(l).into()), base));
            }
            spans.push(Span::styled(" ", base));
        }
        let letter = key
            .as_ref()
            .and_then(crate::shell::quick_menu::key_char)
            .filter(|_| focused && lead.is_none());
        spans.extend(lettered(&name, letter, name_style, mark));
        spans.extend([
            Span::styled(" ".repeat(usize::from(pad)), base),
            Span::styled(count, base.patch(count_style)),
            Span::styled(" ", base),
        ]);
        let line = Line::from(spans);
        frame.render_widget(Paragraph::new(line), row);
        hits.node(
            row,
            super::tree::Ids::section(n),
            HitTarget::Row {
                tool: index,
                pane: SECTIONS,
                row: u64::try_from(n).unwrap_or(u64::MAX),
            },
        );
        // The tutorial's chapter 7 lights these two rows (Q8).
        match s {
            SectionId::Keymap => hits.name(row, crate::tutorial::anchor::Region::KeymapSection),
            SectionId::Tutorial => hits.name(row, crate::tutorial::anchor::Region::TutorialSection),
            _ => {}
        }
    }
    // A3: the list's scroll bar, over its last column.
    // QA A3: beside the pane divider the track would read as a double
    // rule, so only the thumb is drawn (the deck's full-width list keeps
    // its track).
    crate::ui::kit::scrollbar::pane_as(
        inner,
        (index, SECTIONS),
        (
            list.len() as u64,
            u64::from(inner.height),
            t.sec_scroll as u64,
        ),
        frame.buffer_mut(),
        hits,
        theme,
        if deck {
            crate::ui::kit::scrollbar::Look::Pane
        } else {
            crate::ui::kit::scrollbar::Look::ThumbOnly
        },
    );
}

/// The banner lines above the rows (§8.1, §8.2, §11.2).
fn banner(t: &Settings, w: u16, theme: &Theme) -> Vec<(String, Style, Option<ButtonId>)> {
    let mut out = Vec::new();
    let danger = Style::default().fg(theme.danger);
    let text = Style::default().fg(theme.text);
    if let Some(f) = &t.failure {
        let err = format!("✗ {}", t.short_error(&f.error));
        for (i, l) in word_wrap(&err, w.saturating_sub(1)).into_iter().enumerate() {
            out.push((
                if i == 0 {
                    format!(" {l}")
                } else {
                    format!("   {l}")
                },
                danger,
                None,
            ));
        }
        // Playtest #6: started with this file broken, its built-in
        // defaults are what runs (there were no last good settings).
        let on_defaults = t.config.as_ref().is_some_and(|c| {
            c.broken
                .iter()
                .any(|e| e.path().is_some() && e.path() == f.error.path())
        });
        let active = if on_defaults {
            "The built-in defaults are in use"
        } else {
            "The last good settings stay active"
        };
        if t.file.unparseable.is_some() {
            out.push((
                "   The file does not parse, so hexe will not rewrite it.".to_owned(),
                text,
                None,
            ));
            out.push((
                if on_defaults {
                    "   Showing the built-in defaults, read-only · fix the file and it reloads."
                        .to_owned()
                } else {
                    "   Showing the last good settings, read-only.".to_owned()
                },
                text,
                None,
            ));
        } else if f.error.to_string().contains("[[actions]]") {
            out.push((format!("   {active} · fix it in config.toml"), text, None));
        } else {
            out.push((format!("   {active} · fix this value"), text, None));
        }
        out.push((String::new(), text, None));
        out.push((
            "   [ Copy path ]".to_owned(),
            Style::default().fg(theme.accent),
            Some(ButtonId::CopyFile),
        ));
        out.push((String::new(), text, None));
    }
    if t.section == SectionId::Oracle {
        for l in word_wrap(PRIVACY, w.saturating_sub(2)) {
            out.push((format!(" {l}"), text, None));
        }
        out.push((String::new(), text, None));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_fields(
    t: &Settings,
    index: TabId,
    inner: Rect,
    focused: bool,
    deck: bool,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    cx: &RenderCx,
) -> (usize, usize) {
    let theme = cx.theme;
    // Banners, pinned above the rows.
    let banners = banner(t, inner.width.saturating_sub(2), theme);
    let mut y = inner.y;
    for (text, style, button) in &banners {
        if y >= inner.y + inner.height {
            break;
        }
        let r = Rect::new(inner.x, y, inner.width, 1);
        frame.render_widget(Paragraph::new(Line::styled(text.clone(), *style)), r);
        if let Some(b) = button {
            let w = width(text.trim_start());
            hits.control(
                Rect::new(inner.x + 3, y, w.min(inner.width.saturating_sub(3)), 1),
                HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(*b)))),
            );
        }
        y += 1;
    }
    // PC2 §18.2: the pinned line of a plugin section (never scrolled
    // away), then a blank row.
    if let Some(sec) = t.plugin_section() {
        if y < inner.y + inner.height {
            let w = inner.width.saturating_sub(2);
            let text = super::plugin_render::pinned(sec, w);
            frame.render_widget(
                Paragraph::new(Line::styled(format!(" {text}"), theme.muted())),
                Rect::new(inner.x, y, inner.width, 1),
            );
            // PC6 §13.8 (U3): the closing `Extensions` is a link (drawn
            // as one, and a hit target), never a word that only looks
            // clickable.
            if let Some((col, lw)) = super::plugin_render::pinned_link(sec, w) {
                let r = Rect::new(inner.x + 1 + col, y, lw, 1).intersection(inner);
                frame.render_widget(
                    Paragraph::new(Line::styled(
                        "Extensions",
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::UNDERLINED),
                    )),
                    r,
                );
                hits.control(
                    r,
                    HitTarget::Button(Box::new(Action::Shell(
                        crate::shell::quick_menu::ShellCmd::Extensions,
                    ))),
                );
            }
        }
        y = (y + 2).min(inner.y + inner.height);
    }
    let body_h = (inner.y + inner.height).saturating_sub(y);
    // The footer: 3 rows (1 below 80 columns), hidden in short panes; the
    // keymap editor's capture panel takes its place, taller (J2).
    let footer_h: u16 = if t.section == SectionId::Keymap && t.keys.capture.is_some() {
        super::keys_render::capture_height(body_h)
    } else if deck {
        u16::from(body_h >= 7)
    } else if body_h >= 9 {
        3
    } else {
        0
    };
    let rows_area = Rect::new(inner.x, y, inner.width, body_h.saturating_sub(footer_h));
    hits.note(index, FIELDS, LayoutNote::Area(rows_area));
    let section_rows = t.rows(t.section);
    let lines = lines(t, t.section);
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("  Nothing here", theme.muted())),
            Rect {
                height: 1,
                ..rows_area
            },
        );
    }
    let label_w = t
        .plugins
        .registry
        .rows(t.section)
        .map(|s| width(s.label))
        .max()
        .unwrap_or(12)
        // 32: the user-decided `Manual request scope enforcement` (SCOPE-MAN);
        // every other label fits 24, so only Scope's column is wider.
        .clamp(12, 32);
    let label_w = match t.section {
        _ if t.plugin_section().is_some() => t
            .plugin_section()
            .map_or(12, super::plugin_render::label_width),
        s if s.editable() => label_w,
        // Action titles are long: at most a third of the pane, so the keys
        // fit.
        SectionId::Keymap => super::keys_render::label_width(t).min((inner.width / 3).max(12)),
        _ => section_rows
            .iter()
            .filter_map(|r| match r {
                Row::Entry { label, .. } => Some(width(label)),
                Row::Wordlist(name) => Some(width(name)),
                _ => None,
            })
            .max()
            .unwrap_or(12)
            .clamp(8, 24),
    };
    let wide = inner.width + 2 >= DOC_COLUMN_FROM;
    let max = lines
        .len()
        .saturating_sub(usize::from(rows_area.height.max(1)));
    let top = t.scroll.min(max);
    for (n, line) in lines
        .iter()
        .enumerate()
        .skip(top)
        .take(usize::from(rows_area.height))
    {
        let ly = rows_area.y + u16::try_from(n - top).unwrap_or(0);
        let r = Rect::new(rows_area.x, ly, rows_area.width, 1);
        let Some(i) = line.row else { continue };
        let Some(row) = section_rows.get(i) else {
            continue;
        };
        let selected = i == t.row && row.selectable();
        match &line.kind {
            LineKind::Names(note) => {
                let x = r.x.saturating_add(label_w + 3).min(r.right());
                draw_candidates(
                    note,
                    Rect::new(x, r.y, r.right() - x, 1),
                    frame,
                    hits,
                    theme,
                );
            }
            LineKind::Sub { text, error } => {
                let fg = if *error { theme.danger } else { theme.warn };
                let indent = " ".repeat(usize::from(label_w) + 3);
                let room = rows_area.width.saturating_sub(label_w + 4);
                let text = if text.starts_with("! ") || text.starts_with("  Enter") {
                    format!(
                        "   {}",
                        ellipsize(text.trim_start(), rows_area.width.saturating_sub(4))
                    )
                } else {
                    format!("{indent}{}", ellipsize(text.trim_start(), room))
                };
                frame.render_widget(
                    Paragraph::new(Line::styled(text, Style::default().fg(fg))),
                    r,
                );
            }
            LineKind::Row => {
                draw_row(
                    t, index, i, row, selected, focused, label_w, wide, r, frame, hits, theme,
                    &cx.labels,
                );
                // The tutorial's `region:selected row` (Q8, chapter 7).
                if selected {
                    hits.name(r, crate::tutorial::anchor::Region::SelectedRow);
                }
            }
        }
    }
    // A3: the rows' scroll bar, over their last column.
    crate::ui::kit::scrollbar::pane(
        rows_area,
        (index, FIELDS),
        lines.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
    if footer_h > 0 {
        let fy = rows_area.y + rows_area.height;
        let f = Rect::new(inner.x, fy, inner.width, footer_h);
        if t.plugin_section().is_some() {
            super::plugin_render::draw_footer(t, f, deck, frame, hits, theme);
        } else if t.section == SectionId::Keymap && t.keys.capture.is_some() {
            super::keys_render::draw_capture(t, f, frame, hits, theme, &cx.labels);
        } else if t.section == SectionId::Keymap {
            super::keys_render::draw_footer(t, f, deck, frame, hits, theme, &cx.labels);
        } else {
            draw_footer(t, f, deck, frame, hits, theme, &cx.labels);
        }
    }
    let shown = usize::from(rows_area.height);
    (top, lines.len().saturating_sub(top).saturating_sub(shown))
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    t: &Settings,
    index: TabId,
    i: usize,
    row: &Row,
    selected: bool,
    focused: bool,
    label_w: u16,
    wide: bool,
    r: Rect,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    labels: &crate::keymap::label::Labeler,
) {
    let base = if selected && focused {
        theme.selected()
    } else {
        theme.base()
    };
    let marker = if selected { "▸" } else { " " };
    // The row first: its widget buttons are pushed later, so they win.
    if row.selectable() {
        hits.node(
            r,
            super::tree::Ids::row(i),
            HitTarget::Row {
                tool: index,
                pane: FIELDS,
                row: u64::try_from(i).unwrap_or(u64::MAX),
            },
        );
    }
    let mut spans = vec![
        Span::styled(" ", base),
        Span::styled(marker, base.patch(theme.accented())),
        Span::styled(" ", base),
    ];
    let label = |s: &str| format!("{:<w$}", ellipsize(s, label_w), w = usize::from(label_w));
    match row {
        Row::Blank => return,
        Row::Plugin(n) => {
            super::plugin_render::row_spans(t, *n, base, label_w, r, hits, theme, &mut spans);
        }
        Row::Rule(n) => {
            // MR: the `match-replace` tour lights the selected rule.
            if selected {
                hits.name(r, crate::tutorial::anchor::Region::RuleRow);
            }
            super::rules_ui::row_spans(t, *n, base, label_w, r, hits, theme, &mut spans);
        }
        Row::KeyContext | Row::KeySearch | Row::Binding(_) => {
            super::keys_render::row_spans(
                t, i, row, selected, base, label_w, wide, r, hits, theme, labels, &mut spans,
            );
        }
        Row::Heading(h) => {
            let rule = "─".repeat(usize::from(r.width.saturating_sub(width(h) + 5).min(40)));
            let line = Line::from(vec![
                Span::raw("   "),
                Span::styled(
                    format!("{h} "),
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Span::styled(rule, Style::default().fg(theme.border)),
            ]);
            frame.render_widget(Paragraph::new(line), r);
            return;
        }
        Row::Note { text, warn } => {
            let st = if *warn {
                Style::default().fg(theme.warn)
            } else {
                theme.muted()
            };
            let text = ellipsize(text, r.width.saturating_sub(3));
            frame.render_widget(Paragraph::new(Line::styled(format!("   {text}"), st)), r);
            return;
        }
        Row::Extension(name) => {
            super::browser_ext::row_spans(t, name, base, label_w, r, hits, theme, &mut spans);
        }
        Row::Button(b @ (ButtonId::AddWordlist | ButtonId::AddExtension), text) => {
            // §4.6: the add row turns into the name, then the path input.
            let adding = if *b == ButtonId::AddExtension {
                t.adding_extension()
            } else {
                t.adding_wordlist()
            };
            if adding.is_none() {
                let w = width(text).min(r.width.saturating_sub(3));
                hits.control(
                    Rect::new(r.x + 3, r.y, w, 1),
                    HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(*b)))),
                );
            }
            match adding {
                Some((name, line, _)) => {
                    let lead = match name {
                        None => "name ".to_owned(),
                        Some(n) => format!("{} = ", model::escape(n)),
                    };
                    spans.push(Span::styled(lead.clone(), base.fg(theme.text)));
                    let room = r.width.saturating_sub(3 + width(&lead) + 3);
                    push_input(&mut spans, line, room.min(48), base, theme);
                }
                None => spans.push(Span::styled((*text).to_owned(), base.fg(theme.accent))),
            }
        }
        Row::Button(b @ ButtonId::AddUpstreamRule, text) => {
            let next = t.rule_views().len();
            if t.rule_input(next).is_some() {
                super::upstream::rule_spans(t, next, base, r, theme, &mut spans);
            } else {
                let w = width(text).min(r.width.saturating_sub(3));
                hits.control(
                    Rect::new(r.x + 3, r.y, w, 1),
                    HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(*b)))),
                );
                spans.push(Span::styled((*text).to_owned(), base.fg(theme.accent)));
            }
        }
        Row::UpstreamRule(i) => {
            super::upstream::rule_spans(t, *i, base, r, theme, &mut spans);
        }
        Row::UpstreamPassword(i) => {
            let Some((who, value, set)) = t.upstream_password(*i) else {
                return;
            };
            let who = ellipsize(&who, r.width / 2);
            let room = r.width.saturating_sub(width(&who) + 3 + 3 + 1);
            spans.push(Span::styled(format!("{who}   "), base.fg(theme.text)));
            match t.upstream_password_input(*i) {
                Some(line) => push_masked(&mut spans, line, room.min(48), base, theme),
                None => {
                    let fg = if set { theme.text } else { theme.warn };
                    let room = room.saturating_sub(10);
                    spans.push(Span::styled(ellipsize(&value, room), base.fg(fg)));
                    push_right(&mut spans, r.width, "keychain", base.patch(theme.muted()));
                }
            }
        }
        Row::Button(ButtonId::AllTips, text) => {
            // Q8: a box like the tips' (all ticked: on).
            let on = t.tutorial_rows.tips.iter().all(|r| r.on);
            let mark = if on { "[x] " } else { "[ ] " };
            hits.control(
                Rect::new(r.x + 3, r.y, 4, 1),
                HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(
                    ButtonId::AllTips,
                )))),
            );
            spans.push(Span::styled(mark, base.fg(theme.text)));
            spans.push(Span::styled(
                (*text).to_owned(),
                base.fg(theme.text).add_modifier(Modifier::BOLD),
            ));
        }
        Row::Tip(n) => {
            let Some(tip) = t.tutorial_rows.tips.get(*n) else {
                return;
            };
            let mark = if tip.on { "[x] " } else { "[ ] " };
            hits.control(
                Rect::new(r.x + 3, r.y, 4, 1),
                HitTarget::Button(Box::new(Action::Tutorial(
                    crate::tutorial::TutorialCmd::TipBox(*n),
                ))),
            );
            let count = if tip.on {
                format!("shown {} of {}", tip.shown.min(tip.max), tip.max)
            } else {
                "hidden".to_owned()
            };
            let room = r.width.saturating_sub(3 + 4 + width(&count) + 3).max(8);
            spans.push(Span::styled(mark, base.fg(theme.text)));
            spans.push(Span::styled(
                format!("{:<w$}", ellipsize(&tip.text, room), w = usize::from(room)),
                base.fg(theme.text),
            ));
            spans.push(Span::styled("  ", base));
            spans.push(Span::styled(count, base.patch(theme.muted())));
        }
        Row::Button(b, text) => {
            // Playtest #9: a model pick's label is the model the test listed.
            let picked;
            let text: &str = match b {
                ButtonId::UseModel(i) => {
                    picked = super::model_setup::pick_label(t, *i);
                    &picked
                }
                _ => text,
            };
            if matches!(
                b,
                ButtonId::ChooseTerminal
                    | ButtonId::ChooseColours
                    | ButtonId::OpenSetup
                    | ButtonId::StartTutorial
                    | ButtonId::OpenExample
                    | ButtonId::Practice
                    | ButtonId::ResetTutorial
                    | ButtonId::TestModel
                    | ButtonId::UseModel(_)
                    | ButtonId::ApprenticeStart
                    | ButtonId::ApprenticeStartTier2
                    | ButtonId::ApprenticeStop
                    | ButtonId::AddRule
                    | ButtonId::PauseRules
                    | ButtonId::AllowRules
                    | ButtonId::AllowExtensions
                    | ButtonId::TestUpstream
            ) {
                // A click runs it (the mouse path to `terminal.choose`).
                let w = width(text).min(r.width.saturating_sub(3));
                hits.control(
                    Rect::new(r.x + 3, r.y, w, 1),
                    HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(*b)))),
                );
            }
            spans.push(Span::styled(text.to_owned(), base.fg(theme.accent)));
        }
        Row::Wordlist(name) => {
            spans.push(Span::styled(label(name), base.fg(theme.text)));
            spans.push(Span::styled("   ", base));
            let path = t
                .wordlists()
                .into_iter()
                .find(|(n, _)| n == name)
                .map(|(_, p)| p)
                .unwrap_or_default();
            let dotted = format!("wordlists.{name}");
            if let Some((line, _)) = t.input_line(&dotted) {
                let room = r.width.saturating_sub(label_w + 6 + 1);
                push_input(&mut spans, line, room.max(8), base, theme);
            } else {
                // §4.5: `✓` / `! not found` / `! not a file` after the path.
                let (mark, fg) = match t.stat(&path) {
                    Some(PathKind::File) => (" ✓", theme.ok),
                    Some(PathKind::Dir | PathKind::Other) => (" ! not a file", theme.warn),
                    Some(PathKind::Missing) => (" ! not found", theme.warn),
                    None => ("", theme.text),
                };
                let room = r.width.saturating_sub(label_w + 6 + 1 + width(mark));
                spans.push(Span::styled(
                    middle_cut(&model::escape(&path), room),
                    base.fg(theme.text),
                ));
                spans.push(Span::styled(mark, base.fg(fg)));
            }
        }
        Row::ApiKey => {
            spans.push(Span::styled(
                label(super::api_key::LABEL),
                base.fg(theme.text),
            ));
            let (value, set) = t.api_key_value();
            spans.push(Span::styled(" ", base));
            spans.push(Span::styled(
                if set { "•" } else { " " },
                base.fg(theme.text),
            ));
            spans.push(Span::styled(" ", base));
            match t.api_key_input() {
                // The key is never drawn: one dot per character typed.
                Some(line) => {
                    let room = r.width.saturating_sub(label_w + 6 + 1).min(48);
                    push_masked(&mut spans, line, room, base, theme);
                }
                None => {
                    let room = r.width.saturating_sub(label_w + 6 + 10);
                    let fg = if set { theme.text } else { theme.text_muted };
                    spans.push(Span::styled(ellipsize(&value, room), base.fg(fg)));
                    push_right(&mut spans, r.width, "keychain", base.patch(theme.muted()));
                }
            }
        }
        Row::Entry {
            label: l, value, ..
        } => {
            spans.push(Span::styled(label(l), base.fg(theme.text)));
            spans.push(Span::styled("   ", base));
            let room = r.width.saturating_sub(label_w + 6 + 9);
            spans.push(Span::styled(
                ellipsize(value, room),
                base.fg(theme.text_muted),
            ));
            push_right(&mut spans, r.width, "read-only", base.patch(theme.muted()));
        }
        Row::Problem(p) => {
            let problems = t.problems();
            let Some(p) = problems.get(*p) else { return };
            let (glyph, fg) = if p.error {
                ("✗ ", theme.danger)
            } else {
                ("! ", theme.warn)
            };
            spans.push(Span::styled(glyph, base.fg(fg)));
            spans.push(Span::styled(
                format!("{}  ", p.place),
                base.fg(theme.text_muted),
            ));
            let room = r.width.saturating_sub(5 + width(&p.place) + 2);
            spans.push(Span::styled(
                ellipsize(&p.message, room),
                base.fg(theme.text),
            ));
        }
        Row::Unknown(u) => {
            let Some(u) = t.file.unknown.get(*u) else {
                return;
            };
            spans.push(Span::styled(label(&u.key), base.fg(theme.text)));
            spans.push(Span::styled(" ", base));
            spans.push(Span::styled("!", base.fg(theme.warn)));
            spans.push(Span::styled(" ", base));
            let room = r.width.saturating_sub(label_w + 6 + 4);
            spans.push(Span::styled(
                ellipsize(&u.message, room),
                base.fg(theme.warn),
            ));
            push_right(&mut spans, r.width, "Del", base.patch(theme.muted()));
        }
        Row::Setting(s) => {
            spans.push(Span::styled(label(s.label), base.fg(theme.text)));
            spans.push(Span::styled(" ", base));
            let dotted = s.dotted();
            let (val, set) = t.value(s);
            let val = val.map(|v| super::upstream::shown_value(s, v));
            let broken = t.broken_key().as_deref() == Some(dotted.as_str());
            let not_listed = matches!((s.kind, t.canonical(s)), (Kind::Enum(cs), Some(v)) if !cs.iter().any(|c| c.value == v) && !registered_provider(t, s, &v));
            let (m, mfg) = if t.pending(s) {
                ("…", theme.text)
            } else if t.project_override(s).is_some() {
                ("◆", theme.info)
            } else if broken || t.row_error(&dotted).is_some() {
                ("✗", theme.danger)
            } else if not_listed || t.guard_holds(s) || cross_field(t, s).is_some() {
                ("!", theme.warn)
            } else if set {
                ("•", theme.text)
            } else {
                (" ", theme.text)
            };
            spans.push(Span::styled(m, base.fg(mfg)));
            spans.push(Span::styled(" ", base));
            let x0 = r.x + 3 + label_w + 3;
            let val_fg = if set { theme.text } else { theme.text_muted };
            // Wide: the value and hint end at a fixed column, the doc
            // column starts 3 cells after it (§3.2).
            let end_col = if wide {
                (label_w + 6 + 50).min(r.width)
            } else {
                r.width
            };
            let right_room = end_col.saturating_sub(label_w + 6);
            let hint = hint_text(t, s);
            let hint_w = hint.as_ref().map_or(0, |h| width(h) + 2);
            let value_room = right_room.saturating_sub(hint_w);
            let mut value_spans: Vec<(String, Style, Option<Action>)> = Vec::new();
            if let Some(input) = t.input_for(&dotted) {
                let cells = value_room.saturating_sub(3).max(4);
                let v = input.line.view(cells);
                let shown = if s.kind == Kind::Secret && !t.revealed(&dotted) {
                    "•".repeat(v.shown.chars().count())
                } else {
                    v.shown.clone()
                };
                let caret = usize::from(v.caret);
                let before: String = shown.chars().take(caret).collect();
                let after: String = shown.chars().skip(caret).collect();
                let fill = usize::from(cells).saturating_sub(shown.chars().count() + 1);
                value_spans.push(("[".to_owned(), base.fg(theme.accent), None));
                value_spans.push((before, base.fg(theme.text), None));
                value_spans.push((CARET.to_owned(), base.fg(theme.accent), None));
                value_spans.push((
                    format!("{after}{}", " ".repeat(fill)),
                    base.fg(theme.text),
                    None,
                ));
                value_spans.push(("]".to_owned(), base.fg(theme.accent), None));
            } else if broken {
                let raw = t.file.raw(s).unwrap_or_default();
                value_spans.push((
                    ellipsize(
                        &model::escape(&super::upstream::shown_text(s, raw)),
                        value_room,
                    ),
                    base.fg(theme.danger),
                    None,
                ));
            } else {
                widget(
                    t,
                    i,
                    s,
                    val.as_ref(),
                    set,
                    value_room,
                    base,
                    val_fg,
                    theme,
                    &mut value_spans,
                );
            }
            let mut x = x0;
            for (text, st, action) in value_spans {
                let w = width(&text);
                if let Some(a) = action {
                    if x < r.x + r.width {
                        hits.control(
                            Rect::new(x, r.y, w.min(r.x + r.width - x), 1),
                            HitTarget::Button(Box::new(a)),
                        );
                    }
                }
                x = x.saturating_add(w);
                spans.push(Span::styled(text, st));
            }
            let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
            if let Some(h) = hint {
                let pad = end_col.saturating_sub(used + width(&h) + 1);
                // Dropped first when it does not fit with a gap.
                if pad >= 2 {
                    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
                    let hx = r.x + used + pad;
                    let reveal = s.kind == Kind::Secret;
                    spans.push(Span::styled(
                        h.clone(),
                        base.patch(if reveal {
                            Style::default().fg(theme.accent)
                        } else {
                            theme.muted()
                        }),
                    ));
                    if reveal {
                        hits.control(
                            Rect::new(hx, r.y, width(&h), 1),
                            HitTarget::Button(Box::new(Action::Settings(SettingsCmd::RevealAt(i)))),
                        );
                    }
                }
            }
            if wide {
                let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
                let start = end_col.saturating_add(2);
                let pad = start.saturating_sub(used);
                spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
                let doc_w = r.width.saturating_sub(start + 1);
                spans.push(Span::styled(
                    ellipsize(s.doc, doc_w),
                    base.patch(theme.muted()),
                ));
            }
        }
    }
    // An open field is the row's one span that is a caret.
    if spans.iter().any(|s| s.content == CARET) {
        hits.text_field(r);
    }
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    if selected && focused {
        spans.push(Span::styled(
            " ".repeat(usize::from(r.width.saturating_sub(used))),
            base,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
}

fn push_right(spans: &mut Vec<Span<'static>>, w: u16, text: &str, st: Style) {
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    let pad = w.saturating_sub(used + width(text) + 1);
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(usize::from(pad))));
        spans.push(Span::styled(text.to_owned(), st));
    }
}

/// The right-edge hint of a setting (range, `ip:port`, `v show`).
fn hint_text(t: &Settings, s: &Setting) -> Option<String> {
    let dotted = s.dotted();
    if s.applies == Applies::Restart && t.restart_pending(&dotted) {
        return Some("restart to apply".to_owned());
    }
    match s.kind {
        Kind::Secret => Some(
            if t.revealed(&dotted) {
                "v hide"
            } else {
                "v show"
            }
            .to_owned(),
        ),
        Kind::Enum(choices) => {
            let now = t.canonical(s);
            let at = now
                .as_deref()
                .and_then(|v| choices.iter().position(|c| c.value == v));
            at.map(|a| format!("{} of {}", a + 1, choices.len()))
        }
        Kind::Bool if s.guard.is_some() => Some("asks".to_owned()),
        ref k => model::range_hint(k),
    }
}

/// True when `v` is the `[oracle] backend` value of a provider a plugin
/// registered (PC7): listed, though not one of the built-in choices.
fn registered_provider(t: &Settings, s: &Setting, v: &str) -> bool {
    super::is_oracle_backend(s)
        && super::provider_label(&t.oracle_providers, v).is_some_and(|(_, ok)| ok)
}

/// The value widget's pieces (text, style, click action).
#[allow(clippy::too_many_arguments)]
fn widget(
    t: &Settings,
    row: usize,
    s: &Setting,
    val: Option<&Val>,
    set: bool,
    room: u16,
    base: Style,
    fg: ratatui::style::Color,
    theme: &Theme,
    out: &mut Vec<(String, Style, Option<Action>)>,
) {
    let st = base.fg(fg);
    match (s.kind, val) {
        (Kind::Bool, Some(Val::Bool(b))) => {
            let text = if *b { "[x] on" } else { "[ ] off" };
            out.push((
                text.to_owned(),
                st,
                Some(Action::Settings(SettingsCmd::ToggleAt(row))),
            ));
        }
        (Kind::Enum(choices), v) => {
            let now = t.canonical(s);
            let off_list = now
                .as_deref()
                .filter(|v| !choices.iter().any(|c| c.value == *v));
            let _ = v;
            // PC7: a plugin's Oracle provider shows its title, marked
            // `◇`; one that is not there says so in the warning colour.
            let provider = off_list
                .filter(|_| super::is_oracle_backend(s))
                .and_then(|v| super::provider_label(&t.oracle_providers, v));
            let off_text = match (&provider, off_list) {
                (Some((label, true)), _) => {
                    let chip = if set {
                        base.patch(theme.active_subtab())
                    } else {
                        base.fg(theme.text_muted).add_modifier(Modifier::BOLD)
                    };
                    Some((format!("[{label}]"), chip))
                }
                (Some((label, false)), _) => Some((format!("[{label}]"), base.fg(theme.warn))),
                (None, Some(v)) => Some((format!("[{}]", model::escape(v)), base.fg(theme.warn))),
                (None, None) => None,
            };
            // Chips when they fit; else the cycler.
            let n = u16::try_from(choices.len()).unwrap_or(u16::MAX);
            let chips_w: u16 = choices.iter().map(|c| width(c.value)).sum::<u16>()
                + 2 * n.saturating_sub(1)
                + 2
                + off_text.as_ref().map_or(0, |(t, _)| width(t) + 2);
            if chips_w <= room {
                if let Some((text, style)) = off_text {
                    out.push((text, style, None));
                    out.push(("  ".to_owned(), base, None));
                }
                for (ci, c) in choices.iter().enumerate() {
                    let current = now.as_deref() == Some(c.value);
                    let (text, cst) = if current {
                        let chip = if set {
                            base.patch(theme.active_subtab())
                        } else {
                            base.fg(theme.text_muted).add_modifier(Modifier::BOLD)
                        };
                        (format!("[{}]", c.value), chip)
                    } else if c.unavailable.is_some() {
                        (c.value.to_owned(), base.fg(theme.text_disabled))
                    } else {
                        (c.value.to_owned(), base.fg(theme.text_muted))
                    };
                    out.push((
                        text,
                        cst,
                        Some(Action::Settings(SettingsCmd::Pick(row, ci))),
                    ));
                    if ci + 1 < choices.len() {
                        out.push(("  ".to_owned(), base, None));
                    }
                }
            } else {
                let v = match &provider {
                    Some((label, _)) => label.clone(),
                    None => model::escape(&now.unwrap_or_default()),
                };
                out.push((
                    "‹ ".to_owned(),
                    base.fg(theme.accent),
                    Some(Action::Settings(SettingsCmd::StepAt(row, false))),
                ));
                out.push((ellipsize(&v, room.saturating_sub(4)), st, None));
                out.push((
                    " ›".to_owned(),
                    base.fg(theme.accent),
                    Some(Action::Settings(SettingsCmd::StepAt(row, true))),
                ));
            }
        }
        (Kind::Int { unit, special, .. }, Some(Val::Int(n))) => {
            let mut text = model::number(*n, unit);
            if let Some((v, name)) = special {
                if v == *n {
                    text.push_str(&format!(" · {name}"));
                }
            }
            out.push((text, st, None));
        }
        (Kind::Float { .. }, Some(Val::Float(f))) => out.push((model::float(*f), st, None)),
        (Kind::AutoOrInt { .. }, Some(Val::Int(n))) => out.push((format!("{n} px"), st, None)),
        (Kind::Secret, Some(Val::Str(v))) if !v.is_empty() => {
            let text = if t.revealed(&s.dotted()) {
                ellipsize(&model::escape(v), room)
            } else {
                "•••••••• set".to_owned()
            };
            out.push((text, st, None));
        }
        (Kind::Str { .. } | Kind::Path { .. }, Some(Val::Str(v))) if !v.is_empty() => {
            let status = match s.kind {
                Kind::Path { dir } => match t.stat(v) {
                    Some(PathKind::Dir) if dir => Some((" ✓", theme.ok)),
                    Some(PathKind::File) if !dir => Some((" ✓", theme.ok)),
                    Some(PathKind::Missing) => Some((" ! not found", theme.warn)),
                    Some(_) if dir => Some((" ! not a directory", theme.warn)),
                    Some(_) => Some((" ! not a file", theme.warn)),
                    None => None,
                },
                _ => None,
            };
            let sw = status.map_or(0, |(s, _)| width(s));
            out.push((
                middle_cut(&model::escape(v), room.saturating_sub(sw)),
                st,
                None,
            ));
            if let Some((text, c)) = status {
                out.push((text.to_owned(), base.fg(c), None));
            }
        }
        (Kind::Str { .. } | Kind::Path { .. } | Kind::Secret, Some(Val::Str(_))) => {
            let text = match s.unset {
                Some(u) => format!("unset · {u}"),
                None => "unset".to_owned(),
            };
            out.push((text, base.fg(theme.text_muted), None));
        }
        (_, Some(Val::Str(v))) => {
            out.push((ellipsize(&model::escape(v), room), st, None));
        }
        (_, None) => {
            let text = match s.unset {
                Some(u) => format!("unset · {u}"),
                None => "unset".to_owned(),
            };
            out.push((text, base.fg(theme.text_muted), None));
        }
        // SC2: a list row reads `a, b` (`none` when empty).
        (Kind::Str { .. }, Some(Val::Other(raw)))
            if s.is_list() && model::list_text(raw).is_some() =>
        {
            let text = model::list_text(raw).unwrap_or_default();
            if text.is_empty() {
                out.push(("none".to_owned(), base.fg(theme.text_muted), None));
            } else {
                out.push((ellipsize(&model::escape(&text), room), st, None));
            }
        }
        (_, Some(other)) => {
            let raw = match other {
                Val::Other(r) => r.clone(),
                Val::Bool(b) => b.to_string(),
                Val::Int(i) => i.to_string(),
                Val::Float(f) => model::float(*f),
                Val::Str(s) => s.clone(),
            };
            out.push((
                ellipsize(&model::escape(&raw), room),
                base.fg(theme.warn),
                None,
            ));
        }
    }
}

/// `text` cut in the middle to `max` cells (both ends identify it).
pub(super) fn middle_cut(text: &str, max: u16) -> String {
    if width(text) <= max || max < 5 {
        return ellipsize(text, max);
    }
    let half = usize::from(max.saturating_sub(1) / 2);
    let chars: Vec<char> = text.chars().collect();
    let head: String = chars.iter().take(half).collect();
    let tail_n = usize::from(max.saturating_sub(1)) - half;
    let tail: String = chars
        .iter()
        .skip(chars.len().saturating_sub(tail_n))
        .collect();
    format!("{head}…{tail}")
}

/// The doc footer (§3.1): the key path rule, the doc, then default,
/// source, when it applies and the Reset button.
fn draw_footer(
    t: &Settings,
    f: Rect,
    deck: bool,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    _labels: &crate::keymap::label::Labeler,
) {
    let row = t.selected();
    if let Some(Row::Problem(i)) = row {
        if let Some(p) = t.problems().get(i) {
            draw_problem_footer(t, p, f, deck, frame, theme);
            return;
        }
    }
    let setting = match &row {
        Some(Row::Setting(s)) => Some(*s),
        _ => None,
    };
    let (path, doc, info) = match (&row, setting) {
        (_, Some(s)) => footer_setting(t, s),
        (Some(r), _) if super::upstream::footer(t, r).is_some() => {
            super::upstream::footer(t, r).unwrap_or_default()
        }
        (Some(Row::Wordlist(name)), _) => {
            let users = t.wordlist_users(name);
            let path = t
                .wordlists()
                .into_iter()
                .find(|(n, _)| n == name)
                .map(|(_, p)| p)
                .unwrap_or_default();
            let mut info = Vec::new();
            if path.starts_with('~') {
                info.push(
                    crate::engine::scope_file::expand_home(&path)
                        .display()
                        .to_string(),
                );
            }
            info.push(if users.is_empty() {
                "no action uses it".to_owned()
            } else {
                format!("used by {}", users.join(", "))
            });
            // K4: while the path is typed the footer names the field's
            // keys (Tab completes, so the way out is named beside it).
            if t.input_line(&format!("wordlists.{name}")).is_some() {
                info = path_keys();
            }
            (
                format!("[wordlists] {name}"),
                "A text file, one word per line · Enter edits the path, Del removes it".to_owned(),
                info,
            )
        }
        // BX-E: an extension row and its add steps.
        (Some(Row::Extension(name)), _) => {
            let editing = t
                .input_line(&format!("browser.extensions.{name}"))
                .is_some();
            (
                format!("[browser.extensions] {name}"),
                "An unpacked extension folder · Space: on for this project · Enter: folder · \
                 Del: remove"
                    .to_owned(),
                if editing {
                    path_keys()
                } else {
                    vec![
                        "On: its files as they are now are allowed on this machine".to_owned(),
                        "Changed files ask again before HEXE's browser loads them".to_owned(),
                    ]
                },
            )
        }
        (Some(Row::Button(ButtonId::AddExtension, _)), _) if t.adding_extension().is_some() => {
            match t.adding_extension().and_then(|(name, _, _)| name) {
                None => (
                    "[browser.extensions] new entry".to_owned(),
                    "A name for the extension: 1-32 of letters, digits, - and _".to_owned(),
                    vec![
                        "Enter goes on to the folder".to_owned(),
                        "Esc drops it".to_owned(),
                    ],
                ),
                Some(name) => (
                    format!("[browser.extensions] {name}"),
                    "The unpacked folder holding manifest.json · ~ is your home".to_owned(),
                    path_keys(),
                ),
            }
        }
        // `+ add wordlist` open: the footer follows its step (review
        // should-fix 6).
        (Some(Row::Button(ButtonId::AddWordlist, _)), _) if t.adding_wordlist().is_some() => {
            // Review should-fix 6: the step guidance is split over the doc
            // row and the info row so it is not cut at 80 columns (L3/L5).
            match t.adding_wordlist().and_then(|(name, _, _)| name) {
                None => (
                    "[wordlists] new entry".to_owned(),
                    "A name actions use for {wordlist}: 1-64 of a-z 0-9 _ -".to_owned(),
                    vec![
                        "Enter goes on to the path".to_owned(),
                        "Esc drops it".to_owned(),
                    ],
                ),
                Some(name) => (
                    format!("[wordlists] {name}"),
                    "A text file, one word per line · ~ is your home".to_owned(),
                    path_keys(),
                ),
            }
        }
        (Some(Row::Unknown(u)), _) => {
            let u = t.file.unknown.get(*u);
            (
                u.map(|u| format!("[{}] {}", u.path.join("."), u.key))
                    .unwrap_or_default(),
                u.map(|u| u.message.clone()).unwrap_or_default(),
                vec!["Del removes it from config.toml".to_owned()],
            )
        }
        _ => (
            t.section.table().unwrap_or(t.section.title()).to_owned(),
            section_doc(t),
            Vec::new(),
        ),
    };
    if deck {
        let mut text = doc.clone();
        if let Some(d) = info.first() {
            if width(&format!("{text} · {d}")) <= f.width.saturating_sub(1) {
                text = format!("{text} · {}", d.to_lowercase());
            }
        }
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", ellipsize(&text, f.width.saturating_sub(1))),
                theme.muted(),
            )),
            Rect { height: 1, ..f },
        );
        return;
    }
    let rule_w = f.width.saturating_sub(width(&path) + 2);
    let rule = Line::from(vec![
        Span::styled(format!(" {path} "), Style::default().fg(theme.text_muted)),
        Span::styled(
            "─".repeat(usize::from(rule_w)),
            Style::default().fg(theme.border),
        ),
    ]);
    frame.render_widget(Paragraph::new(rule), Rect { height: 1, ..f });
    let guard = setting.and_then(|s| {
        let v = t.value(s).0?;
        guard_trips(s, &v).map(|g| guard_copy(g, &v).1)
    });
    let doc_line = match guard {
        Some(consequence) => Line::styled(
            format!(" {}", ellipsize(consequence, f.width.saturating_sub(1))),
            Style::default().fg(theme.warn),
        ),
        None => Line::styled(
            format!(" {}", ellipsize(&doc, f.width.saturating_sub(1))),
            Style::default().fg(theme.text),
        ),
    };
    frame.render_widget(
        Paragraph::new(doc_line),
        Rect::new(f.x, f.y + 1, f.width, 1),
    );
    // Line 3: parts dropped from the end when they do not fit; the reset
    // button stays (it is the mouse path for reset).
    let button = setting
        .filter(|s| t.current_raw(s).is_some())
        .map(|s| match schema::default_of(s) {
            // A long list does not fit: the button says what it does.
            Some(_) => Some(format!("[ Reset to {} ]", default_text(s)))
                .filter(|b| width(b) + 2 <= f.width)
                .unwrap_or_else(|| "[ Reset to default ]".to_owned()),
            None => "[ Reset ]".to_owned(),
        })
        .or_else(|| matches!(row, Some(Row::Unknown(_))).then(|| "[ Remove ]".to_owned()));
    let room = f
        .width
        .saturating_sub(2 + button.as_ref().map_or(0, |b| width(b) + 3));
    let mut text = String::new();
    for part in &info {
        let next = if text.is_empty() {
            part.clone()
        } else {
            format!("{text} · {part}")
        };
        if width(&next) > room {
            break;
        }
        text = next;
    }
    let mut spans = vec![Span::styled(format!(" {text}"), theme.muted())];
    if let Some(b) = button {
        let sep = if text.is_empty() { "" } else { " · " };
        spans.push(Span::styled(sep, theme.muted()));
        let x = f.x + 1 + width(&text) + width(sep);
        spans.push(Span::styled(b.clone(), Style::default().fg(theme.accent)));
        hits.control(
            Rect::new(
                x,
                f.y + 2,
                width(&b).min(f.width.saturating_sub(x - f.x)),
                1,
            ),
            HitTarget::Button(Box::new(Action::Settings(SettingsCmd::Button(
                ButtonId::Reset,
            )))),
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(f.x, f.y + 2, f.width, 1),
    );
}

/// The footer of a Problems row (UX §16.8 #4): its place and what `Enter`
/// does on the rule, then the loader's full message over the two rows
/// below (rows cut it; nothing else in hexe shows it whole).
fn draw_problem_footer(
    t: &Settings,
    p: &model::Problem,
    f: Rect,
    deck: bool,
    frame: &mut Frame,
    theme: &Theme,
) {
    let message = model::escape(&p.message);
    if deck {
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", ellipsize(&message, f.width.saturating_sub(1))),
                theme.muted(),
            )),
            Rect { height: 1, ..f },
        );
        return;
    }
    let head = format!("{} · {}", p.place, t.problem_outcome(p));
    let head = ellipsize(&head, f.width.saturating_sub(4));
    let rule_w = f.width.saturating_sub(width(&head) + 2);
    let rule = Line::from(vec![
        Span::styled(format!(" {head} "), Style::default().fg(theme.text_muted)),
        Span::styled(
            "─".repeat(usize::from(rule_w)),
            Style::default().fg(theme.border),
        ),
    ]);
    frame.render_widget(Paragraph::new(rule), Rect { height: 1, ..f });
    let w = f.width.saturating_sub(2);
    let lines = word_wrap(&message, w);
    let room = usize::from(f.height.saturating_sub(1));
    for (n, l) in lines.iter().take(room).enumerate() {
        let last = n + 1 == room && lines.len() > room;
        let text = if last {
            // The rest of the message on the last row, cut.
            ellipsize(&lines[n..].join(" "), w)
        } else {
            l.clone()
        };
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {text}"),
                Style::default().fg(theme.text),
            )),
            Rect::new(f.x, f.y + 1 + u16::try_from(n).unwrap_or(0), f.width, 1),
        );
    }
}

/// The default of `s` as the footer names it (`3`, `on`, `auto`).
fn default_text(s: &Setting) -> String {
    match schema::default_of(s).map(Val::of_toml) {
        Some(Val::Bool(b)) => if b { "on" } else { "off" }.to_owned(),
        Some(Val::Int(n)) => n.to_string(),
        Some(Val::Float(f)) => model::float(f),
        Some(Val::Str(v)) if v.is_empty() => "unset".to_owned(),
        Some(Val::Str(v)) => v,
        Some(Val::Other(r)) => r,
        None => "unset".to_owned(),
    }
}

/// What Tab does in a wordlist's path field (K4), for the footer. Tab
/// completes, and with nothing to complete (an empty field, or the last
/// Tab found no match) it moves to the next row as everywhere else; the
/// hint says both. The long form, `Tab completes (or moves on if nothing
/// matches)`, does not fit the footer at 80 columns beside `Shift+Tab
/// out`, so the short true form is used at every width (at 80 columns
/// the line ends after `Shift+Tab out`; the status line names Enter).
pub(super) const PATH_TAB_HINT: &str = "Tab completes, else moves on";

/// The keys of a wordlist's path field (K4), for the footer: Tab
/// completes, so the way out of the field is named beside it.
fn path_keys() -> Vec<String> {
    vec![
        PATH_TAB_HINT.to_owned(),
        "Shift+Tab out".to_owned(),
        "Enter saves".to_owned(),
        "Esc drops".to_owned(),
    ]
}

/// The names the last Tab found (K4), as the Target import prompt lists
/// them (`a.txt  b.txt  lists/  +3 more · type to narrow`), each name a
/// click target that completes the path with it.
fn draw_candidates(
    note: &CompletionNote,
    r: Rect,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
) {
    if r.width == 0 {
        return;
    }
    let line = note.line(r.width);
    frame.render_widget(
        Paragraph::new(Line::styled(ellipsize(&line, r.width), theme.muted())),
        r,
    );
    let CompletionNote::Names(names, _) = note else {
        return;
    };
    // The line lists the names in order, two spaces apart, as many as fit.
    let mut x = r.x;
    let mut rest = line.as_str();
    for (n, name) in names.iter().enumerate() {
        let shown = crate::tools::proxy::columns::clean(name);
        let Some(after) = rest.strip_prefix(shown.as_str()) else {
            break;
        };
        let w = width(&shown);
        if x.saturating_add(w) > r.right() {
            break;
        }
        let cell = Rect::new(x, r.y, w, 1);
        frame
            .buffer_mut()
            .set_style(cell, Style::default().fg(theme.accent));
        hits.control(
            cell,
            HitTarget::Button(Box::new(Action::Settings(SettingsCmd::PathPick(n)))),
        );
        x = x.saturating_add(w).saturating_add(2);
        rest = after.strip_prefix("  ").unwrap_or("");
    }
}

/// The footer of a setting: key path, doc, and the info parts.
fn footer_setting(t: &Settings, s: &Setting) -> (String, String, Vec<String>) {
    let dotted = s.dotted();
    let mut info = Vec::new();
    let broken = t.broken_key().as_deref() == Some(dotted.as_str());
    if broken {
        info.push(format!("Default {}", default_text(s)));
        info.push("Enter fixes it".to_owned());
        info.push("Del removes the value".to_owned());
        return (s.display_path(), s.doc.to_owned(), info);
    }
    info.push(match schema::default_of(s) {
        Some(_) => format!("Default {}", default_text(s)),
        None => "Unset by default".to_owned(),
    });
    match (t.file.text.is_some(), t.file.line(s)) {
        // B10 (QA-2328): during the tutorial's preview the text is the
        // in-memory one; naming a line of config.toml would be false.
        (_, Some(_)) if t.preview => info.push("previewed · config.toml is not written".to_owned()),
        (_, Some(l)) => info.push(format!("set in config.toml:{l}")),
        (false, None) => info.push("No config.toml yet · your first change creates it".to_owned()),
        (true, None) if s.is(&["render"], "protocol") && t.file.raw(&model::GRAPHICS).is_some() => {
            info.push("written as graphics (the old name)".to_owned());
        }
        (true, None) => info.push("not in config.toml".to_owned()),
    }
    if t.file.raw(s).is_some_and(|r| {
        Val::parse(r)
            .as_str()
            .is_some_and(|v| schema::alias_of(s, v).is_some())
    }) {
        info.push("written as full (an alias)".to_owned());
    }
    info.push(match s.applies {
        Applies::Now => "applies now".to_owned(),
        Applies::Restart => "restart".to_owned(),
    });
    if let Some(v) = t.project_override(s) {
        let shown = match v {
            Val::Str(x) => x,
            Val::Int(n) => n.to_string(),
            Val::Float(f) => model::float(f),
            Val::Bool(b) => if b { "on" } else { "off" }.to_owned(),
            Val::Other(r) => r,
        };
        info.insert(
            0,
            format!("◆ Project {} sets {}", t.project.0, model::escape(&shown)),
        );
    }
    if s.is(&["logging"], "level") {
        info.push("HEXE_LOG and --debug win over this".to_owned());
    }
    if s.is(&["ui"], "theme")
        && t.config
            .as_ref()
            .is_some_and(|c| c.theme.inherits.is_some())
    {
        info.push("theme.toml inherits decides".to_owned());
    }
    if let (Kind::Path { .. }, Some(Val::Str(p))) = (s.kind, t.value(s).0) {
        if p.starts_with('~') {
            info.push(
                crate::engine::scope_file::expand_home(&p)
                    .display()
                    .to_string(),
            );
        }
    }
    (s.display_path(), s.doc.to_owned(), info)
}

/// The caret of an open input.
pub(super) const CARET: &str = "▏";

/// An open input as `[before▏after   ]` in `cells` cells (§4.9).
pub(super) fn push_input(
    spans: &mut Vec<Span<'static>>,
    line: &crate::tools::recast::input::LineInput,
    cells: u16,
    base: Style,
    theme: &Theme,
) {
    let cells = cells.saturating_sub(3).max(4);
    let v = line.view(cells);
    let caret = usize::from(v.caret);
    let before: String = v.shown.chars().take(caret).collect();
    let after: String = v.shown.chars().skip(caret).collect();
    let fill = usize::from(cells).saturating_sub(v.shown.chars().count() + 1);
    spans.push(Span::styled("[", base.fg(theme.accent)));
    spans.push(Span::styled(before, base.fg(theme.text)));
    spans.push(Span::styled(CARET, base.fg(theme.accent)));
    spans.push(Span::styled(
        format!("{after}{}", " ".repeat(fill)),
        base.fg(theme.text),
    ));
    spans.push(Span::styled("]", base.fg(theme.accent)));
}

/// A masked field in `room` cells: one dot per character typed, never the
/// text.
fn push_masked(
    spans: &mut Vec<Span<'static>>,
    line: &crate::tools::recast::input::LineInput,
    room: u16,
    base: Style,
    theme: &Theme,
) {
    let cells = room.saturating_sub(3).max(4);
    let v = line.view(cells);
    let n = v.shown.chars().count();
    let caret = usize::from(v.caret).min(n);
    let fill = usize::from(cells).saturating_sub(n + 1);
    // Dots `a..b`, the selected ones (Ctrl+A, E8) in the
    // selection tokens: the mask shows what a key will
    // replace, never what was typed.
    let (sel_s, sel_e) = v.selected.unwrap_or((0, 0));
    let marked = theme.on_selection(base.fg(theme.selection_fg));
    let dots = |a: usize, b: usize| -> [Span<'static>; 3] {
        let (s, e) = (sel_s.clamp(a, b), sel_e.clamp(a, b));
        [
            Span::styled("•".repeat(s - a), base.fg(theme.text)),
            Span::styled("•".repeat(e - s), marked),
            Span::styled("•".repeat(b - e), base.fg(theme.text)),
        ]
    };
    spans.push(Span::styled("[", base.fg(theme.accent)));
    spans.extend(dots(0, caret));
    spans.push(Span::styled(CARET, base.fg(theme.accent)));
    spans.extend(dots(caret, n));
    spans.push(Span::styled(" ".repeat(fill), base.fg(theme.text)));
    spans.push(Span::styled("]", base.fg(theme.accent)));
}

/// The one line about a section without a selected setting.
fn section_doc(t: &Settings) -> String {
    match t.section {
        SectionId::Problems => "Every error and warning of the last load".to_owned(),
        SectionId::Wordlists => {
            "Named wordlists for service actions ({wordlist}) · Enter edits, Del removes".to_owned()
        }
        SectionId::Editors | SectionId::Tools | SectionId::Actions => {
            format!(
                "Edit {} in config.toml",
                t.section.table().unwrap_or_default()
            )
        }
        SectionId::Project => "The open project's settings".to_owned(),
        SectionId::Keymap => {
            "Your keymap.toml: only bindings that differ from the defaults".to_owned()
        }
        SectionId::Files => "Where hexe reads its configuration".to_owned(),
        _ => String::new(),
    }
}
