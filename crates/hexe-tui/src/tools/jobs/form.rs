//! The Run a tool form (`docs/ux/jobs.md` §4): a tool (nmap, ffuf,
//! subfinder or sslscan), a target typed by the user and, for ffuf, a
//! wordlist.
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

/// Why `target` is not one for tool `id`, beyond what every tool refuses
/// (playtest I1): sslscan scans one TLS endpoint, so a URL, a path or a
/// CIDR block is not a target for it. `None`: fine.
pub fn target_problem(id: &str, target: &str) -> Option<&'static str> {
    if id != SSLSCAN {
        return None;
    }
    if target.contains("://") {
        return Some("sslscan takes host[:port], not a URL");
    }
    if target.contains('/') {
        return Some("sslscan takes one host[:port], not a path or a range");
    }
    None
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
    /// The wordlist path (ffuf).
    pub wordlist: LineInput,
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

    /// The fields in Tab order.
    fn order(&self) -> Vec<FormFocus> {
        let mut v = vec![FormFocus::Tool, FormFocus::Target];
        if self.wants_wordlist() {
            v.push(FormFocus::Wordlist);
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
        if self.focus == FormFocus::Wordlist && !self.wants_wordlist() {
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
            FormFocus::Target => &mut self.target,
            FormFocus::Wordlist => &mut self.wordlist,
        };
        match input.handle(action) {
            InputOutcome::Commit => FormOutcome::Review,
            InputOutcome::Cancel => FormOutcome::Cancel,
            InputOutcome::Edited => {
                self.error = None;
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
            assert_eq!(target_problem("nmap", bad), None, "other tools: {bad}");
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
