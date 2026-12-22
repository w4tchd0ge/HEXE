//! The Run a tool form (`docs/ux/jobs.md` §4): a tool (nmap, ffuf,
//! subfinder or sslscan), a target typed by the user and, for ffuf, a
//! wordlist; for subfinder, the `All sources (slower)` checkbox (`-all`, on
//! by default: playtest B5, PT-G2.2).
//! Enter reviews: the exact command is shown in a confirmation before
//! anything runs. The form lives in a `[text_input]` chain, so typing keys
//! arrive as [`Action::Key`].

use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The built-in tools the form offers: id, what the target is.
pub const TOOLS: [(&str, &str); 4] = [
    (
        "nmap",
        "Host, IP or CIDR · top 1000 ports, service versions",
    ),
    ("ffuf", "URL with FUZZ where words go · needs a wordlist"),
    ("subfinder", "A domain · passive sources, no traffic to it"),
    // Playtest I1.
    (
        "sslscan",
        "host[:port] · TLS protocols, ciphers and the certificate",
    ),
];

/// The id of the TLS scanner, whose target is `host[:port]` only.
pub const SSLSCAN: &str = "sslscan";

/// The id of the subdomain finder, which has the `All sources` checkbox.
pub const SUBFINDER: &str = "subfinder";

/// The checkbox's label (PT-G2.2, user decision B5).
pub const ALL_SOURCES_LABEL: &str = "All sources (slower)";

/// The checkbox's help line, shown while it has focus.
pub const ALL_SOURCES_HELP: &str =
    "-all asks every passive source: more names, slower · Space ticks";

/// Why `target` is not one for tool `id`, beyond what every tool refuses
/// (playtest I1): sslscan scans one TLS endpoint, so a URL, a path or a
/// CIDR block is not a target for it. QA-2980: what the confirmation shows
/// is what runs, so nmap (which scans hosts, a `:port` as `-p`) and
/// subfinder (which takes a domain) refuse a URL rather than scan what the
/// URL does not say, and subfinder refuses a `:port`. `None`: fine.
pub fn target_problem(id: &str, target: &str) -> Option<&'static str> {
    match id {
        SSLSCAN if target.contains("://") => Some("sslscan takes host[:port], not a URL"),
        SSLSCAN if target.contains('/') => {
            Some("sslscan takes one host[:port], not a path or a range")
        }
        "nmap" if target.contains("://") => {
            Some("nmap takes host[:port], an IP or a CIDR, not a URL")
        }
        "subfinder" if target.contains("://") || target.contains('/') => {
            Some("subfinder takes a domain, not a URL or a range")
        }
        "subfinder" if target.contains(':') => Some("subfinder takes a domain, not host:port"),
        _ => None,
    }
}

/// One tool the form offers (QA-2357: the built-ins, then every
/// `[tools.<id>]` of the config).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormTool {
    /// The tool id (`nmap`, `curlhead`).
    pub id: String,
    /// What the target is (the help line).
    pub hint: String,
    /// A `[tools.<id>]` entry: its argv was never reviewed by HEXE, so its
    /// runs always confirm.
    pub custom: bool,
    /// Not installed, with the install hint (from the startup probe; `None`
    /// when found or not checked yet).
    pub missing: Option<String>,
}

impl FormTool {
    /// The built-in tools, in form order.
    pub fn builtins() -> Vec<FormTool> {
        TOOLS
            .iter()
            .map(|(id, hint)| FormTool {
                id: (*id).to_owned(),
                hint: (*hint).to_owned(),
                custom: false,
                missing: None,
            })
            .collect()
    }
}

/// Which part of the form has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFocus {
    /// The tool chips.
    Tool,
    /// The target field.
    Target,
    /// The wordlist field (ffuf only).
    Wordlist,
    /// The `All sources (slower)` checkbox (subfinder only).
    AllSources,
}

/// What feeding the form an action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    /// Enter: build the command and ask.
    Review,
    /// Esc: close.
    Cancel,
    /// Something changed.
    Edited,
    /// Not for the form.
    Ignored,
}

/// The open form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunForm {
    /// Index into [`Self::tools`].
    pub tool: usize,
    /// The tools offered (never empty: the built-ins at least).
    pub tools: Vec<FormTool>,
    /// The target.
    pub target: LineInput,
    /// The wordlist path (ffuf): a `Field(Path)`.
    pub wordlist: LineInput,
    /// The wordlist's Tab completion (rule 12: the path field's, the
    /// kit's).
    pub wordlist_complete: crate::ui::kit::form::PathComplete,
    /// subfinder's `All sources (slower)` (`-all`); on by default (B5).
    pub all_sources: bool,
    /// Focused part.
    pub focus: FormFocus,
    /// Why the last review failed (local text).
    pub error: Option<String>,
    /// A note above the fields (the job being retyped, QA-158). Holds a
    /// stored command: drawn escaped.
    pub note: Option<String>,
}

impl RunForm {
    /// A form for `tool`, prefilled with `target`; the target has focus.
    #[cfg_attr(not(test), allow(dead_code))] // tests; the tool builds with `with_tools`
    pub fn new(tool: usize, target: &str, wordlist: &str) -> Self {
        Self::with_tools(FormTool::builtins(), tool, target, wordlist)
    }

    /// A form offering `tools` (the built-ins are used when it is empty).
    pub fn with_tools(tools: Vec<FormTool>, tool: usize, target: &str, wordlist: &str) -> Self {
        let tools = if tools.is_empty() {
            FormTool::builtins()
        } else {
            tools
        };
        Self {
            tool: tool.min(tools.len() - 1),
            tools,
            target: LineInput::selected(target),
            wordlist: LineInput::new(wordlist),
            wordlist_complete: Default::default(),
            all_sources: true,
            focus: FormFocus::Target,
            error: None,
            note: None,
        }
    }

    /// The chosen tool's id.
    pub fn tool_id(&self) -> &str {
        self.tools.get(self.tool).map_or("nmap", |t| t.id.as_str())
    }

    /// The chosen tool.
    pub fn chosen(&self) -> Option<&FormTool> {
        self.tools.get(self.tool)
    }

    /// Whether the wordlist field is shown.
    pub fn wants_wordlist(&self) -> bool {
        self.tool_id() == "ffuf"
    }

    /// Whether the `All sources (slower)` checkbox is shown.
    pub fn wants_all_sources(&self) -> bool {
        self.tool_id() == SUBFINDER
    }

    /// Whether the form has a third row (the wordlist or the checkbox).
    pub fn has_third_row(&self) -> bool {
        self.wants_wordlist() || self.wants_all_sources()
    }

    /// Ticks or clears `All sources (slower)`.
    pub fn toggle_all_sources(&mut self) {
        self.all_sources = !self.all_sources;
        self.error = None;
    }

    /// The tool arguments the form's options give: `Some([])` replaces
    /// subfinder's default `-all` when the checkbox is clear; `None` keeps
    /// the adapter's defaults.
    pub fn tool_args(&self) -> Option<Vec<String>> {
        (self.wants_all_sources() && !self.all_sources).then(Vec::new)
    }

    /// The fields in Tab order.
    fn order(&self) -> Vec<FormFocus> {
        let mut v = vec![FormFocus::Tool, FormFocus::Target];
        if self.wants_wordlist() {
            v.push(FormFocus::Wordlist);
        }
        if self.wants_all_sources() {
            v.push(FormFocus::AllSources);
        }
        v
    }

    /// Moves focus to the next (or previous) field, wrapping.
    pub fn step_focus(&mut self, forward: bool) {
        let order = self.order();
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = order.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.focus = order.get(next).copied().unwrap_or(FormFocus::Target);
    }

    /// Picks tool `i` (clamped); the wordlist field goes with ffuf.
    pub fn pick_tool(&mut self, i: usize) {
        self.tool = i.min(self.tools.len() - 1);
        if (self.focus == FormFocus::Wordlist && !self.wants_wordlist())
            || (self.focus == FormFocus::AllSources && !self.wants_all_sources())
        {
            self.focus = FormFocus::Target;
        }
        self.error = None;
    }

    /// Focuses field `n` of [`FormFocus`] in display order (a click).
    pub fn focus_field(&mut self, n: u8) {
        self.focus = match n {
            0 => FormFocus::Tool,
            1 => FormFocus::Target,
            _ if self.wants_wordlist() => FormFocus::Wordlist,
            _ if self.wants_all_sources() => FormFocus::AllSources,
            _ => FormFocus::Target,
        };
    }

    /// The placeholder of the target field.
    pub fn placeholder(&self) -> &'static str {
        match self.tool_id() {
            "ffuf" => "https://app.test/FUZZ",
            "subfinder" => "example.com",
            SSLSCAN => "host[:port]",
            "nmap" => "10.0.0.5, scanme.example or 10.0.0.0/24",
            _ => "a URL, host, IP or CIDR · one, no spaces",
        }
    }

    /// Feeds the form an action.
    pub fn handle(&mut self, action: &Action) -> FormOutcome {
        match action {
            Action::FocusNext => {
                self.step_focus(true);
                return FormOutcome::Edited;
            }
            Action::FocusPrev => {
                self.step_focus(false);
                return FormOutcome::Edited;
            }
            Action::Confirm => return FormOutcome::Review,
            Action::Cancel => return FormOutcome::Cancel,
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Enter => {
                return FormOutcome::Review;
            }
            Action::Key(c) if c.key == Key::Esc => return FormOutcome::Cancel,
            _ => {}
        }
        let n = self.tools.len().max(1);
        let input = match self.focus {
            FormFocus::Tool => {
                return match action {
                    Action::Key(c)
                        if c.mods == Mods::NONE && matches!(c.key, Key::Left | Key::Up) =>
                    {
                        self.pick_tool((self.tool + n - 1) % n);
                        FormOutcome::Edited
                    }
                    Action::Key(c)
                        if c.mods == Mods::NONE
                            && matches!(c.key, Key::Right | Key::Down | Key::Char(' ')) =>
                    {
                        self.pick_tool((self.tool + 1) % n);
                        FormOutcome::Edited
                    }
                    Action::ScrollUp => {
                        self.pick_tool((self.tool + n - 1) % n);
                        FormOutcome::Edited
                    }
                    Action::ScrollDown => {
                        self.pick_tool((self.tool + 1) % n);
                        FormOutcome::Edited
                    }
                    _ => FormOutcome::Ignored,
                };
            }
            FormFocus::AllSources => {
                return match action {
                    Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Char(' ') => {
                        self.toggle_all_sources();
                        FormOutcome::Edited
                    }
                    _ => FormOutcome::Ignored,
                };
            }
            FormFocus::Target => &mut self.target,
            FormFocus::Wordlist => &mut self.wordlist,
        };
        match input.handle(action) {
            InputOutcome::Commit => FormOutcome::Review,
            InputOutcome::Cancel => FormOutcome::Cancel,
            InputOutcome::Edited => {
                self.error = None;
                if self.focus == FormFocus::Wordlist {
                    self.wordlist_complete.edited();
                }
                FormOutcome::Edited
            }
            InputOutcome::Ignored => FormOutcome::Ignored,
        }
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
    fn tab_order_follows_the_tool_and_chips_cycle() {
        let mut f = RunForm::new(0, "", "");
        assert_eq!(f.focus, FormFocus::Target);
        f.handle(&Action::FocusNext);
        assert_eq!(f.focus, FormFocus::Tool, "nmap has no wordlist: wraps");
        assert_eq!(f.handle(&key(Key::Right)), FormOutcome::Edited);
        assert_eq!(f.tool_id(), "ffuf");
        f.handle(&Action::FocusPrev);
        assert_eq!(f.focus, FormFocus::Wordlist);
        f.handle(&key(Key::Char('/')));
        assert_eq!(f.wordlist.text(), "/");
        // Leaving ffuf moves focus off the hidden wordlist field.
        f.pick_tool(2);
        assert_eq!(f.focus, FormFocus::Target);
        f.focus = FormFocus::Tool;
        f.handle(&key(Key::Right));
        assert_eq!(f.tool_id(), "sslscan", "playtest I1: the fourth tool");
        assert_eq!(f.placeholder(), "host[:port]");
        f.handle(&key(Key::Right));
        assert_eq!(f.tool_id(), "nmap", "wraps");
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Review);
        assert_eq!(f.handle(&Action::Cancel), FormOutcome::Cancel);
    }

    /// PT-G2.2 (user decision B5): subfinder's `All sources (slower)` is a
    /// visible checkbox, ticked by default; Space and Tab reach it, other
    /// tools never show it.
    #[test]
    fn subfinder_all_sources_is_a_checkbox_ticked_by_default() {
        let mut f = RunForm::new(2, "example.com", "");
        assert_eq!(f.tool_id(), SUBFINDER);
        assert!(f.wants_all_sources() && f.all_sources);
        assert_eq!(f.tool_args(), None, "ticked: the adapter's -all stays");
        f.handle(&Action::FocusNext);
        assert_eq!(f.focus, FormFocus::AllSources);
        // Typing does nothing here; Space clears it; Enter still reviews.
        assert_eq!(f.handle(&key(Key::Char('x'))), FormOutcome::Ignored);
        assert_eq!(f.handle(&key(Key::Char(' '))), FormOutcome::Edited);
        assert!(!f.all_sources);
        assert_eq!(f.tool_args(), Some(Vec::new()));
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Review);
        f.handle(&Action::FocusNext);
        assert_eq!(f.focus, FormFocus::Tool, "wraps");
        // A click on its row focuses it (the click also ticks: mod.rs).
        f.focus_field(2);
        assert_eq!(f.focus, FormFocus::AllSources);
        // Another tool: no checkbox, focus back on the target, no args.
        f.pick_tool(0);
        assert_eq!(f.focus, FormFocus::Target);
        assert!(!f.wants_all_sources());
        assert_eq!(f.tool_args(), None);
        assert!(!f.order().contains(&FormFocus::AllSources));
    }

    /// Playtest I1: sslscan's target is one TLS endpoint.
    #[test]
    fn sslscan_takes_a_host_and_port_only() {
        for ok in [
            "example.com",
            "example.com:8443",
            "10.0.0.5:443",
            "[::1]:443",
        ] {
            assert_eq!(target_problem(SSLSCAN, ok), None, "{ok}");
        }
        for bad in ["https://example.com/", "example.com/login", "10.0.0.0/24"] {
            assert!(target_problem(SSLSCAN, bad).is_some(), "{bad}");
            assert_eq!(target_problem("ffuf", bad), None, "other tools: {bad}");
        }
    }

    /// QA-2980: nmap and subfinder refuse what they would not scan as
    /// shown; nmap takes `host:port` (scanned as `-p`) and CIDR blocks.
    #[test]
    fn nmap_and_subfinder_refuse_what_they_would_not_scan_as_shown() {
        for ok in [
            "10.0.0.5",
            "10.0.0.5:8080",
            "[::1]:22",
            "10.0.0.0/24",
            "a.test",
        ] {
            assert_eq!(target_problem("nmap", ok), None, "{ok}");
        }
        assert!(target_problem("nmap", "http://a.test:8080/").is_some());
        assert_eq!(target_problem("subfinder", "example.com"), None);
        for bad in ["example.com:443", "https://example.com/", "example.com/x"] {
            assert!(target_problem("subfinder", bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn typing_replaces_the_prefilled_target() {
        let mut f = RunForm::new(0, "old.test", "");
        for c in "10.0.0.5".chars() {
            f.handle(&key(Key::Char(c)));
        }
        assert_eq!(f.target.text(), "10.0.0.5");
        f.error = Some("x".into());
        f.handle(&key(Key::Backspace));
        assert_eq!(f.error, None, "editing clears the error");
    }
}
