//! Settings actions (J5). They live in
//! [`Action::Settings`](crate::action::Action) so the palette lists each
//! one with its live binding (`docs/ux/settings.md` §10).

use crate::action::Category;
use crate::config::schema::SectionId;

/// A button row or banner button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonId {
    /// `[ Copy path ]`: the config directory.
    CopyDir,
    /// `[ Copy path ]`: `config.toml`.
    CopyFile,
    /// `[ Show keyboard shortcuts ]`.
    ShowKeys,
    /// The footer's `[ Reset to … ]`.
    Reset,
    /// `+ add wordlist` (§4.6, L3).
    AddWordlist,
    /// Display's `[ Choose your terminal… ]`: runs `terminal.choose` (Q9,
    /// `onboarding.md` §6.4; the mouse path to the step).
    ChooseTerminal,
    /// Display's `[ Choose your colours… ]`: runs `theme.choose`
    /// (`onboarding.md` §7; the mouse path to the card).
    ChooseColours,
    /// Startup's `[ Your setup… ]`: runs `setup.open` (FIRSTRUN,
    /// `first-run.md`; the mouse path to the card).
    OpenSetup,
    /// Tutorial › `All tips`: every tip on, or off (Q8).
    AllTips,
    /// Tutorial › `[ Start the tutorial ]`.
    StartTutorial,
    /// Tutorial › `[ Open example project ]`.
    OpenExample,
    /// Tutorial › `[ Practice tasks ]`.
    Practice,
    /// Tutorial › `[ Reset tutorial progress ]` (asks first).
    ResetTutorial,
    /// Apprentice › `[ Test connection ]` (playtest #9).
    TestModel,
    /// Apprentice › `[ Use <id> ]`: the n-th model the test listed.
    UseModel(u8),
    /// Apprentice › `[ Start · Tier 1 ]`: runs `apprentice.start`.
    ApprenticeStart,
    /// Apprentice › `[ Start · Tier 2… ]`: asks, then runs
    /// `apprentice.start_tier2`.
    ApprenticeStartTier2,
    /// Apprentice › `[ Stop ]`: runs `apprentice.halt`.
    ApprenticeStop,
    /// Proxy › `[ Add rule ]`: the match-and-replace form (MR).
    AddRule,
    /// Proxy › `[ Pause all ]` / `[ Resume all ]`: every proxy rule (MR).
    PauseRules,
    /// Proxy › `[ Allow project rules… ]`: asks to allow the project's
    /// proxy rules waiting for consent on this machine (MR review).
    AllowRules,
    /// Upstream proxy › `[ Test the proxies ]`.
    TestUpstream,
    /// Upstream proxy › `+ add rule`.
    AddUpstreamRule,
    /// Browser › `+ add extension` (BX-E): a name, then the folder.
    AddExtension,
    /// Browser › `[ Allow this project's extensions… ]` (BX-E).
    AllowExtensions,
}

/// Something the user can do in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsCmd {
    /// Go to Settings.
    Show,
    /// Go to the active tool's section (Proxy → Proxy, Tools → Jobs).
    ShowForTool,
    /// Edit, toggle, open the value menu, or run the button of the row.
    Edit,
    /// Toggle a bool, or the next value of an enum (wrapping).
    Toggle,
    /// Next value (a step for numbers; stops at the end).
    NextValue,
    /// Previous value.
    PrevValue,
    /// Ten steps forward.
    NextValueBig,
    /// Ten steps back.
    PrevValueBig,
    /// Reset to default (removes the key); on an unknown key, removes it.
    Reset,
    /// Undo the last Settings change of this session.
    Undo,
    /// Show or hide a secret.
    Reveal,
    /// Open `config.toml` (copies its path until the external-file editor
    /// lands, J5+).
    OpenFile,
    /// Copy the setting's key (`mouse.scroll_lines`).
    CopyKey,
    /// Mouse: show section `SectionId` (a Sections row, a Problems jump).
    OpenSection(SectionId),
    /// Show section `SectionId` and focus its settings: its letter in the
    /// Sections list (`[settings_sections]`, drawn highlighted while the
    /// list has focus; `shell.md` L19 "second-level letters").
    GoSection(SectionId),
    /// Mouse: select field row `n` and set choice `c` of its enum.
    Pick(usize, usize),
    /// Mouse: select field row `n` and toggle it (`[x] on`).
    ToggleAt(usize),
    /// Mouse: select field row `n` and step it (`‹` / `›`).
    StepAt(usize, bool),
    /// Mouse: select field row `n` and show or hide its secret.
    RevealAt(usize),
    /// Mouse: run a button.
    Button(ButtonId),
    /// Mouse: complete the open wordlist path with candidate `n` of the
    /// names Tab listed (K4).
    PathPick(usize),
    /// Mouse: show deck member `n` (below 80 columns).
    ShowPane(usize),
    /// A value-menu row: choice `c` of the selected setting.
    MenuPick(usize),
    /// Keymap editor (J2): capture a key to add to the selected action.
    KeyAdd,
    /// Keymap editor: remove the selected key of the selected action.
    KeyRemove,
    /// Keymap editor: reset the selected action's keys in this context to
    /// the defaults (removes its `keymap.toml` entry).
    KeyReset,
    /// Mouse: select key chip `chip` of binding row `row` (the last chip is
    /// `+ add`).
    KeyChip(usize, usize),
    /// Mouse: select chip `chip` of binding row `row` and capture its new
    /// key (a double click; `+ add` adds one).
    KeyCapture(usize, usize),
    /// Show keymap context `Context::ALL[n]` (the context menu, a click).
    KeyContext(usize),
    /// Mouse: the previous / next keymap context (`‹` / `›`).
    KeyContextStep(bool),
    /// Mouse: button `n` of the capture panel.
    CaptureButton(usize),
    /// Show the `n`-th plugin section and focus its fields (PC2,
    /// `settings.open_plugin`: the palette, the Extensions line).
    OpenPlugin(u16),
    /// Move the selected list item up (the list editor, PC2).
    MoveUp,
    /// Move the selected list item down.
    MoveDown,
    /// Mouse: select field row `n` and edit it (`edit…`).
    EditAt(usize),
    /// Mouse, list editor: select row `n` (again: edit it).
    EditorRow(usize),
    /// Mouse, list editor: move item `n` up (`true`) or down.
    EditorMove(usize, bool),
    /// Mouse, list editor: remove item `n`.
    EditorRemove(usize),
    /// Mouse, list editor: the add row.
    EditorAdd,
    /// Mouse, list editor: `[ Close ]`.
    EditorClose,
}

impl SettingsCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<SettingsCmd> {
        let mut v = vec![
            Self::Show,
            Self::ShowForTool,
            Self::Edit,
            Self::Toggle,
            Self::NextValue,
            Self::PrevValue,
            Self::NextValueBig,
            Self::PrevValueBig,
            Self::Reset,
            Self::Undo,
            Self::Reveal,
            Self::OpenFile,
            Self::CopyKey,
            Self::KeyAdd,
            Self::KeyRemove,
            Self::KeyReset,
            Self::OpenPlugin(0),
            Self::MoveUp,
            Self::MoveDown,
        ];
        v.extend(SectionId::ALL.into_iter().map(Self::GoSection));
        v
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Show => return ("settings.show", "Go to Settings", Category::Navigation),
            Self::ShowForTool => {
                return (
                    "settings.show_for_tool",
                    "Open settings for this tool",
                    Category::Navigation,
                )
            }
            Self::Edit => ("settings.edit", "Edit setting"),
            Self::Toggle => ("settings.toggle", "Toggle or next value"),
            Self::NextValue => ("settings.next_value", "Next value"),
            Self::PrevValue => ("settings.prev_value", "Previous value"),
            Self::NextValueBig => ("settings.next_value_big", "Step ×10 up"),
            Self::PrevValueBig => ("settings.prev_value_big", "Step ×10 down"),
            Self::Reset => ("settings.reset", "Reset to default"),
            Self::Undo => ("settings.undo", "Undo last settings change"),
            Self::Reveal => ("settings.reveal", "Show or hide secret"),
            Self::OpenFile => ("settings.open_file", "Copy config.toml path"),
            Self::CopyKey => ("settings.copy_key", "Copy setting key"),
            Self::KeyAdd => ("settings.key_add", "Add key to action"),
            Self::KeyRemove => ("settings.key_remove", "Remove key from action"),
            Self::KeyReset => ("settings.key_reset", "Reset action's keys to default"),
            Self::GoSection(s) => section_meta(s),
            Self::OpenPlugin(_) => ("settings.open_plugin", "Settings: ◇ plugin section"),
            Self::MoveUp => ("settings.move_up", "Move item up"),
            Self::MoveDown => ("settings.move_down", "Move item down"),
            Self::EditAt(_) => return ("mouse.settings_edit", "Edit value", Category::Mouse),
            Self::EditorRow(_) => return ("mouse.settings_item", "Select item", Category::Mouse),
            Self::EditorMove(..) => {
                return ("mouse.settings_item_move", "Move item", Category::Mouse)
            }
            Self::EditorRemove(_) => {
                return ("mouse.settings_item_remove", "Remove item", Category::Mouse)
            }
            Self::EditorAdd => return ("mouse.settings_item_add", "Add item", Category::Mouse),
            Self::EditorClose => {
                return (
                    "mouse.settings_editor_close",
                    "Close editor",
                    Category::Mouse,
                )
            }
            Self::OpenSection(_) => {
                return ("mouse.settings_section", "Show section", Category::Mouse)
            }
            Self::Pick(..) => return ("mouse.settings_pick", "Set value", Category::Mouse),
            Self::ToggleAt(_) => return ("mouse.settings_toggle", "Toggle", Category::Mouse),
            Self::StepAt(..) => return ("mouse.settings_step", "Step value", Category::Mouse),
            Self::RevealAt(_) => {
                return (
                    "mouse.settings_reveal",
                    "Show or hide secret",
                    Category::Mouse,
                )
            }
            Self::Button(_) => return ("mouse.settings_button", "Run button", Category::Mouse),
            Self::PathPick(_) => {
                return (
                    "mouse.settings_path_pick",
                    "Complete the path with this name",
                    Category::Mouse,
                )
            }
            Self::ShowPane(_) => return ("mouse.settings_pane", "Show pane", Category::Mouse),
            Self::MenuPick(_) => return ("mouse.settings_menu_pick", "Set value", Category::Mouse),
            Self::KeyChip(..) => return ("mouse.settings_key_chip", "Select key", Category::Mouse),
            Self::KeyCapture(..) => {
                return ("mouse.settings_key_capture", "Change key", Category::Mouse)
            }
            Self::KeyContext(_) => {
                return (
                    "mouse.settings_key_context",
                    "Show context",
                    Category::Mouse,
                )
            }
            Self::KeyContextStep(_) => {
                return (
                    "mouse.settings_key_context_step",
                    "Next context",
                    Category::Mouse,
                )
            }
            Self::CaptureButton(_) => {
                return (
                    "mouse.settings_capture_button",
                    "Run button",
                    Category::Mouse,
                )
            }
        };
        (id, title, Category::Settings)
    }
}

/// Keymap id and palette title of [`SettingsCmd::GoSection`] for `s`.
fn section_meta(s: SectionId) -> (&'static str, &'static str) {
    match s {
        SectionId::Problems => ("settings.section.problems", "Settings: Problems"),
        SectionId::Proxy => ("settings.section.proxy", "Settings: Proxy"),
        SectionId::UpstreamProxy => (
            "settings.section.upstream_proxy",
            "Settings: Upstream proxy",
        ),
        SectionId::Scope => ("settings.section.scope", "Settings: Scope"),
        SectionId::Browser => ("settings.section.browser", "Settings: Browser"),
        SectionId::Display => ("settings.section.display", "Settings: Display"),
        SectionId::Mouse => ("settings.section.mouse", "Settings: Mouse"),
        SectionId::Clipboard => ("settings.section.clipboard", "Settings: Clipboard"),
        SectionId::Editor => ("settings.section.editor", "Settings: Message editor"),
        SectionId::Editors => ("settings.section.editors", "Settings: Editors"),
        SectionId::Render => ("settings.section.render", "Settings: Render"),
        SectionId::Oracle => ("settings.section.oracle", "Settings: Oracle"),
        SectionId::Apprentice => ("settings.section.apprentice", "Settings: Apprentice"),
        SectionId::Scanner => ("settings.section.scanner", "Settings: Scanner"),
        SectionId::Jobs => ("settings.section.jobs", "Settings: Jobs"),
        SectionId::Findings => ("settings.section.findings", "Settings: Findings"),
        SectionId::Target => ("settings.section.target", "Settings: Target"),
        SectionId::Wordlists => ("settings.section.wordlists", "Settings: Wordlists"),
        SectionId::Startup => ("settings.section.startup", "Settings: Startup"),
        SectionId::Tutorial => ("settings.section.tutorial", "Settings: Tutorial"),
        SectionId::Logging => ("settings.section.logging", "Settings: Logging"),
        SectionId::Tools => ("settings.section.tools", "Settings: Tools"),
        SectionId::Actions => ("settings.section.actions", "Settings: Actions"),
        SectionId::Project => ("settings.section.project", "Settings: Project"),
        SectionId::Keymap => ("settings.section.keymap", "Settings: Keymap"),
        SectionId::Files => ("settings.section.files", "Settings: Files"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = SettingsCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("settings.")));
        for c in all {
            assert_ne!(c.meta().2, Category::Mouse, "{c:?}");
        }
        assert_eq!(SettingsCmd::Pick(0, 0).meta().2, Category::Mouse);
    }
}
