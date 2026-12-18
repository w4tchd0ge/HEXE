//! The selection verbs, app side (P0.1): resolving the focused surface's
//! [`Subject`] once for every verb, and running a verb on it. A child of
//! the app module so it reaches the app's private helpers.
//!
//! Nothing here sends by itself: Send to Transmuter opens a preloaded
//! chain (rule 9), and Quick Cast opens the one fuzz menu (saved Casts, the
//! checks for the selection's context, New Cast…; `tools::quick_cast`). A
//! Cast row hands Ritual an attack it starts through its own scope-checked
//! start path; a check row fires the ordinary scope-attached quick scan.

use super::{AppState, Overlay};
use crate::action::Action;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolId};
use crate::verbs::{Subject, Verb};

impl AppState {
    /// What the focused surface offers the selection verbs: a focused Render
    /// view's selection as shown (else the response), else the focused
    /// editor's selection (else its message). `None`: no such surface.
    pub(crate) fn verb_subject(&self) -> Option<Subject<'_>> {
        let tool = self.active_tool()?;
        if let Some(r) = crate::tools::sources_of(tool).render_source() {
            return Some(Subject::of_shown(r.bytes.as_bytes().to_vec()));
        }
        let focused = tool.focused_editor()?;
        Some(Subject::of_editor(focused.editor))
    }

    /// Runs `verb` on the focused surface's subject, or says why it cannot.
    pub(crate) fn run_verb(&mut self, verb: Verb) {
        // Quick Cast needs what a Subject does not carry (the request's
        // target and the caret when nothing is selected): the tool's
        // `quick_cast_source` captures them, with its own reasons.
        if verb == Verb::QuickCast {
            self.open_quick_cast();
            return;
        }
        let Some(subject) = self.verb_subject().map(Subject::into_owned) else {
            self.toast(
                "Nothing to send · select text in a message",
                ToastLevel::Info,
            );
            return;
        };
        if let Err(reason) = verb.check(&subject) {
            let text = match verb {
                Verb::Transmute | Verb::Pipe | Verb::Recipe => {
                    "Nothing to send · select text in a message".to_owned()
                }
                Verb::QuickCast => crate::tools::quick_cast_toast(reason),
                Verb::SetVar => format!("Set variable · {reason}"),
            };
            self.toast(text, ToastLevel::Info);
            return;
        }
        match verb {
            Verb::Transmute => self.verb_transmute(subject),
            Verb::Pipe => self.verb_pipe(subject),
            Verb::Recipe => self.open_recipe_menu(subject),
            Verb::SetVar => self.verb_set_var(subject),
            Verb::QuickCast => self.open_quick_cast(),
        }
    }

    /// Send to Transmuter (G2): the subject's bytes open as a chain's input.
    fn verb_transmute(&mut self, subject: Subject<'static>) {
        let from_transmuter = self.active_builtin() == Some(ToolId::Transmuter);
        self.run_requests(
            vec![AppRequest::SendToTransmuter {
                bytes: subject.bytes.into_owned(),
                from_transmuter,
            }],
            0,
        );
    }
}

// ---- pipe to shell (P0.4) ---------------------------------------------------

/// Output lines the result dialog shows per stream (the whole output goes
/// to Transmuter or the clipboard).
const PIPE_PREVIEW_LINES: usize = 40;
/// Cells shown of one output line.
const PIPE_PREVIEW_CHARS: usize = 200;

/// A pipe-to-shell run in hand: what is piped, then the command while it
/// runs, then its output while the result dialog is open.
#[derive(Debug, Clone)]
pub(crate) struct PipeJob {
    /// The bytes the command reads on stdin.
    pub bytes: Vec<u8>,
    /// The bytes are a selection in an editor that can be edited, so the
    /// output can take its place.
    pub replaceable: bool,
    /// Where the bytes were selected: the tool, the span and the message,
    /// so `[ Replace selection ]` edits only that selection (QA-2430).
    pub origin: Option<(ToolId, hexe_core::http::Span, hexe_core::http::HttpMessage)>,
    /// The engine's id of the run, while it runs.
    pub run: Option<crate::engine::RequestId>,
    /// What the command printed, once it ended.
    pub output: Option<Box<hexe_core::pipe::PipeOutput>>,
}

/// How the pipe result dialog was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PipeAnswer {
    /// `[ To Transmuter ]`: the output opens as a chain's input.
    Transmute,
    /// An extra button: 0 copies the output, 1 puts it in place of the
    /// selection.
    Extra(u8),
    /// Closed.
    Close,
}

/// `exit 0`, `exit 3`, `signal 9`, `timed out`, `cancelled`.
fn exit_label(exit: hexe_core::pipe::PipeExit) -> String {
    use hexe_core::pipe::PipeExit;
    match exit {
        PipeExit::Code(c) => format!("exit {c}"),
        PipeExit::Signal(s) => format!("signal {s}"),
        PipeExit::TimedOut => "timed out".to_owned(),
        PipeExit::Cancelled => "cancelled".to_owned(),
    }
}

/// The warn row's words for a run that did not end cleanly.
fn failure_label(exit: hexe_core::pipe::PipeExit) -> String {
    use hexe_core::pipe::PipeExit;
    match exit {
        PipeExit::Code(c) => format!("the command failed · exit {c}"),
        PipeExit::Signal(s) => format!("the command was killed · signal {s}"),
        PipeExit::TimedOut => "the command timed out and was stopped".to_owned(),
        PipeExit::Cancelled => "the command was cancelled".to_owned(),
    }
}

/// Cells of a `Pipe did not run · {why}` toast's reason (the toast holds
/// 48; the prefix takes 19).
const PIPE_WHY_CELLS: u16 = 29;

/// The dialog rows for one output stream: a heading with its size, then its
/// first lines (drawn exactly, through the escape model). Returns the index
/// of the first output row.
fn stream_rows(name: &str, out: &hexe_core::tools::Captured, rows: &mut Vec<String>) -> usize {
    use crate::tools::transmuter::size_label;
    let size = if out.bytes.is_empty() {
        "empty".to_owned()
    } else if out.truncated {
        format!("first {} kept", size_label(out.bytes.len()))
    } else {
        size_label(out.bytes.len())
    };
    rows.push(format!("{name} · {size}"));
    let first = rows.len();
    let text = String::from_utf8_lossy(&out.bytes);
    let mut lines = text.lines();
    for line in lines.by_ref().take(PIPE_PREVIEW_LINES) {
        rows.push(line.chars().take(PIPE_PREVIEW_CHARS).collect());
    }
    let more = lines.count();
    if more > 0 {
        rows.push(format!("… {more} more lines"));
    }
    first
}

impl AppState {
    /// Pipe to shell: keeps the subject's bytes and opens the command
    /// prompt (the last command typed is offered again). Runs nothing.
    fn verb_pipe(&mut self, subject: Subject<'static>) {
        use crate::shell::quick_menu::{GoToPrompt, PromptKind};
        use crate::tools::proxy::filter::LineInput;
        if self.engine.is_none() {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        }
        let tool = self.active_builtin();
        let origin = match (tool, subject.span, &subject.message) {
            (Some(tool), Some(span), Some(message)) => Some((tool, span, message.as_ref().clone())),
            _ => None,
        };
        self.pipe = Some(PipeJob {
            replaceable: subject.selected() && subject.editable && origin.is_some(),
            origin,
            bytes: subject.bytes.into_owned(),
            run: None,
            output: None,
        });
        let input = self
            .last_pipe
            .as_deref()
            .map_or_else(LineInput::default, LineInput::with_text);
        self.overlay = Some(Overlay::GoToId(GoToPrompt {
            input,
            error: None,
            kind: PromptKind::Pipe,
            busy: false,
            quiet: false,
        }));
        self.dirty = true;
    }

    /// `Enter` in the pipe prompt: runs the typed command on the engine
    /// (off the UI thread); the prompt stays, saying it runs, until the
    /// command ends or `Esc` cancels it.
    pub(crate) fn submit_pipe(&mut self) {
        let Some(Overlay::GoToId(p)) = &mut self.overlay else {
            return;
        };
        if p.busy {
            return;
        }
        let command = p.input.text().trim().to_owned();
        if command.is_empty() {
            p.error = Some("type a command".to_owned());
            return;
        }
        let (Some(engine), Some(job)) = (self.engine.as_ref(), self.pipe.as_mut()) else {
            self.overlay = None;
            return;
        };
        let request = hexe_core::pipe::PipeRequest::new(command.clone(), job.bytes.clone());
        job.run = Some(engine.pipe(request));
        p.busy = true;
        p.error = Some("running… · Esc cancels".to_owned());
        self.last_pipe = Some(command);
    }

    /// The pipe prompt was closed: a command still running is cancelled and
    /// its answer is dropped.
    pub(crate) fn pipe_abandon(&mut self) {
        if let Some(job) = self.pipe.take() {
            if let (Some(id), Some(engine)) = (job.run, self.engine.as_ref()) {
                engine.pipe_cancel(id);
            }
        }
    }

    /// The engine's answer to a pipe run: the result dialog (the command,
    /// how it ended, the first lines of stdout and stderr) with
    /// `[ To Transmuter ]`, `[ Copy ]`, `[ Replace ]` (the selection) when the
    /// selection can be edited, and `[ Close ]`. An answer to a run that
    /// was abandoned is dropped.
    pub(crate) fn on_piped(
        &mut self,
        request: crate::engine::RequestId,
        result: Result<Box<hexe_core::pipe::PipeOutput>, String>,
    ) {
        let Some(job) = self.pipe.as_mut().filter(|j| j.run == Some(request)) else {
            return;
        };
        job.run = None;
        let job_replaceable = job.replaceable;
        let command = self.last_pipe.clone().unwrap_or_default();
        match &self.overlay {
            Some(Overlay::GoToId(p)) if p.kind == crate::shell::quick_menu::PromptKind::Pipe => {
                self.overlay = None;
            }
            None => {}
            // QA-2430: something else took the prompt's place while the
            // command ran (a dialog a notice opened): it is not replaced.
            Some(_) => {
                self.pipe = None;
                self.toast(
                    "Pipe ended while another window was open · output not shown",
                    ToastLevel::Warn,
                );
                return;
            }
        }
        let out = match result {
            Ok(out) => out,
            Err(why) => {
                self.pipe = None;
                // A toast holds 48 cells; the reason gives way.
                let why = crate::ui::ellipsize(&why, PIPE_WHY_CELLS);
                self.toast(format!("Pipe did not run · {why}"), ToastLevel::Warn);
                return;
            }
        };
        let has_output = !out.stdout.bytes.is_empty();
        let replaceable = job_replaceable && has_output && !out.stdout.truncated;
        let title = format!(
            "Pipe · {} · {} ms",
            exit_label(out.exit),
            out.elapsed.as_millis()
        );
        let mut rows = Vec::new();
        // UX: a failed run must not read like a clean one: a `! ` row in
        // the warn token leads the body.
        let warn = (!out.exit.success()).then(|| {
            rows.push(format!("! {}", failure_label(out.exit)));
            0u16
        });
        rows.push(format!("$ {command}"));
        let mut exact = vec![rows.len() - 1];
        for (name, stream) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
            // An empty stderr is not worth a row.
            if name == "stderr" && stream.bytes.is_empty() {
                continue;
            }
            let first = stream_rows(name, stream, &mut rows);
            exact.extend(first..rows.len());
        }
        if let Some(job) = self.pipe.as_mut() {
            job.replaceable = replaceable;
            job.output = Some(out);
        }
        let mut d = crate::dialog::Dialog::confirm(
            ToolId::Transmuter,
            title,
            Vec::new(),
            "Enter sends the output to Transmuter · Esc closes".to_owned(),
            "To Transmuter",
            false,
        )
        .with_confirm_key('t')
        .with_cancel("Close")
        .with_extra("Copy", 'c');
        if replaceable {
            // QA-2440: `Replace`, not `Replace selection`: the four buttons
            // must fit the 56 inner cells of a 58-wide dialog, or the
            // review layout fills the height and cuts `[ Close ]`.
            d = d.with_extra("Replace", 'r');
        }
        if !has_output {
            // Nothing to send on: Close is the default.
            d.selected = crate::dialog::Button::Cancel;
            d.keys = "No output · Esc closes".to_owned();
        }
        d.exact = exact;
        d.message = rows;
        d.warn = warn;
        d.purpose = crate::dialog::Purpose::Pipe;
        d.paragraphs = true;
        d.review = true;
        self.arm_dialog(&mut d);
        self.show_dialog(d);
    }

    /// The pipe result dialog's answer: the output goes to Transmuter, to
    /// the clipboard, or in place of the selection it came from.
    pub(crate) fn pipe_answer(&mut self, answer: PipeAnswer) {
        let Some(job) = self.pipe.take() else {
            return;
        };
        let Some(out) = job.output else {
            return;
        };
        let stdout = out.stdout.bytes;
        match answer {
            PipeAnswer::Close => {}
            _ if stdout.is_empty() => {
                self.toast("Pipe · the command printed nothing", ToastLevel::Info);
            }
            PipeAnswer::Transmute => self.run_requests(
                vec![AppRequest::SendToTransmuter {
                    bytes: stdout,
                    from_transmuter: false,
                }],
                0,
            ),
            PipeAnswer::Extra(0) => {
                let text = String::from_utf8_lossy(&stdout).into_owned();
                self.copy_text(text, "Copied", "output");
            }
            PipeAnswer::Extra(_) if job.replaceable => {
                // The focused editor must still hold the selection the
                // bytes came from (QA-2430: the prompt is not modal against
                // a dialog a notice opens, so the user may have moved on):
                // then a paste replaces it as one undoable edit.
                let same = job.origin.as_ref().is_some_and(|(tool, span, message)| {
                    self.active_builtin() == Some(*tool)
                        && self
                            .active_tool()
                            .and_then(|t| t.focused_editor())
                            .is_some_and(|f| {
                                f.editor.selection() == Some(*span)
                                    && f.editor.message().as_bytes() == message.as_bytes()
                            })
                });
                if !same {
                    self.toast(
                        "Pipe · the selection changed, nothing replaced",
                        ToastLevel::Info,
                    );
                    return;
                }
                // QA-2438: the bytes as printed (rule 2), not a lossy
                // string through the paste path (which also normalises
                // line ends), over the selection as one undoable edit.
                let bytes = strip_final_newline(&stdout).to_vec();
                let want = job.origin.as_ref().and_then(|(_, span, message)| {
                    let mut out = message.as_bytes().get(..span.start)?.to_vec();
                    out.extend_from_slice(&bytes);
                    out.extend_from_slice(message.as_bytes().get(span.end..)?);
                    Some(out)
                });
                self.toast = None;
                self.apply(Action::ReplaceSelection(
                    crate::external_editor::EditedBytes(bytes),
                ));
                let done = self
                    .active_tool()
                    .and_then(|t| t.focused_editor())
                    .is_some_and(|f| want.as_deref() == Some(f.editor.message().as_bytes()));
                if !done && self.toast.is_none() {
                    self.toast("Pipe · nothing replaced", ToastLevel::Warn);
                }
            }
            PipeAnswer::Extra(_) => {}
        }
    }
}

/// What `[ Replace selection ]` puts in place of the selection: the
/// command's output with **exactly one** final line ending dropped — a
/// trailing `\n`, or `\r\n` — because `echo`, `tr`, `base64` and most
/// filters end what they print with one, and it is not part of the value
/// (QA-2438). Every other byte stays as printed: invalid UTF-8, NULs, a
/// lone final `\r`, and any further line ending (print two to keep one).
pub(crate) fn strip_final_newline(out: &[u8]) -> &[u8] {
    match out {
        [rest @ .., b'\r', b'\n'] | [rest @ .., b'\n'] => rest,
        _ => out,
    }
}

// ---- variables (P0.2) -------------------------------------------------------

/// `Set {{name}} · {home}`, the name cut so the toast fits its 48 cells.
pub(crate) fn set_var_toast(name: &str, home: &str) -> String {
    let fixed = crate::ui::width(&format!("Set {{{{}}}} · {home}"));
    let room = 48u16.saturating_sub(fixed);
    let name = crate::ui::ellipsize(name, room);
    format!("Set {{{{{name}}}}} · {home}")
}

/// The one-time notice for a cast that left `{{name}}` as typed
/// (QA-2431): `{{token}} not filled: host not in scope`, the reason as the
/// attempt recorded it, the name cut so the toast fits its 48 cells.
pub(crate) fn withheld_toast(name: &str, why: Option<hexe_core::vars::WithheldWhy>) -> String {
    use hexe_core::vars::WithheldWhy as W;
    let reason = match why {
        Some(W::NoScopeRule) => "no scope rule",
        Some(W::RequestOutOfScope) => "request not in scope",
        Some(W::OtherOrigin) => "not this origin",
        Some(W::Undefined) => "not defined",
        Some(W::HostOutOfScope) | None => "host not in scope",
    };
    let fixed = crate::ui::width(&format!("{{{{}}}} not filled: {reason}"));
    let room = 48u16.saturating_sub(fixed);
    let name = crate::ui::ellipsize(&crate::ui::escape::escaped_text(name), room);
    format!("{{{{{name}}}}} not filled: {reason}")
}

/// The names a finished cast left as typed, with why (`None` for any other
/// Recast event, and for an attempt that filled everything).
pub(crate) fn withheld_of(
    event: &hexe_core::recast::RecastEvent,
) -> Option<(&[String], Option<hexe_core::vars::WithheldWhy>)> {
    use hexe_core::recast::RecastEvent as E;
    match event {
        E::Completed { item, .. } | E::Failed { item, .. } if !item.withheld.is_empty() => {
            Some((&item.withheld, item.withheld_why))
        }
        _ => None,
    }
}

/// Variables the view lists (the files hold at most 1024 each).
const VARS_SHOWN: usize = 200;
/// Cells shown of a variable's value in the view.
const VAR_VALUE_CHARS: usize = 60;

impl AppState {
    /// Set variable from selection: keeps the selected bytes as the value
    /// and opens the name prompt. Writes nothing until a name is entered.
    fn verb_set_var(&mut self, subject: Subject<'static>) {
        use crate::shell::quick_menu::{GoToPrompt, PromptKind};
        if self.engine.is_none() {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        }
        let Ok(value) = String::from_utf8(subject.bytes.into_owned()) else {
            self.toast("Set variable · the selection is not text", ToastLevel::Info);
            return;
        };
        self.var_value = Some(value);
        self.overlay = Some(Overlay::GoToId(GoToPrompt {
            kind: PromptKind::VarName,
            ..GoToPrompt::default()
        }));
        self.dirty = true;
    }

    /// `Enter` in the variable-name prompt: the kept value becomes the
    /// project variable of that name (a bad name stays, with the reason).
    pub(crate) fn submit_var_name(&mut self) {
        let Some(Overlay::GoToId(p)) = &mut self.overlay else {
            return;
        };
        let name = p.input.text().trim().to_owned();
        if name.is_empty() {
            p.error = Some("type a name".to_owned());
            return;
        }
        let (Some(engine), Some(value)) = (self.engine.as_ref(), self.var_value.as_deref()) else {
            self.overlay = None;
            return;
        };
        match engine.var_set(crate::engine::vars::VarHome::Project, None, &name, value) {
            Ok(()) => {
                // QA-2434: with no project open the value is not kept.
                let home = if engine.var_persists(crate::engine::vars::VarHome::Project) {
                    "project"
                } else {
                    "this session only"
                };
                self.overlay = None;
                self.var_value = None;
                self.toast(set_var_toast(&name, home), ToastLevel::Info);
            }
            Err(e) => {
                let why = match e {
                    hexe_core::vars::VarError::BadName(_) => {
                        "letters, digits, _ - . only".to_owned()
                    }
                    hexe_core::vars::VarError::Reserved(_) => "that name is HEXE's".to_owned(),
                    other => other.to_string(),
                };
                p.error = Some(why);
            }
        }
    }

    /// A Recast event arrived: the first cast of the session that left a
    /// `{{name}}` as typed says so once (the request's note says it for
    /// every attempt; this is the nudge to look there).
    pub(crate) fn vars_withheld_notice(&mut self, event: &hexe_core::recast::RecastEvent) {
        if self.vars_withheld_said {
            return;
        }
        let Some((names, why)) = withheld_of(event) else {
            return;
        };
        let Some(first) = names.first() else { return };
        self.vars_withheld_said = true;
        self.toast(withheld_toast(first, why), ToastLevel::Warn);
    }

    /// `Variables…`: every variable that applies to the focused request's
    /// target (all file scopes when there is none), each with its scope and
    /// whether a narrower scope shadows it; `[ Reload ]` re-reads the files.
    pub(crate) fn show_vars(&mut self) {
        let Some(engine) = self.engine.as_ref() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        let target = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).insertion_target());
        let entries = engine.vars().entries(target.as_ref());
        let title = match &target {
            Some(t) => format!("Variables · {t}"),
            None => "Variables".to_owned(),
        };
        let mut rows: Vec<String> = Vec::new();
        let mut exact: Vec<usize> = Vec::new();
        // QA-2441: a file that did not load is named first, with why; its
        // scope holds nothing until it is fixed and reloaded.
        let broken = engine.vars_not_loaded();
        let warn = (!broken.is_empty()).then_some(0u16);
        for (home, why) in &broken {
            rows.push(format!(
                "! {} variables.toml did not load · {}",
                home.label(),
                vars_reason(why)
            ));
        }
        if !broken.is_empty() {
            rows.push("Its variables are not used until it is fixed; then Reload.".to_owned());
        }
        if entries.is_empty() && !broken.is_empty() {
            rows.push("No variables loaded.".to_owned());
        } else if entries.is_empty() {
            rows.push("No variables yet.".to_owned());
            rows.push(
                "Select text, then Selection ▸ Set variable…, or write \
                 variables.toml in the project or config directory:"
                    .to_owned(),
            );
            exact.push(rows.len());
            rows.push("[vars]".to_owned());
            exact.push(rows.len());
            rows.push("base = \"https://staging.example.com\"".to_owned());
        } else {
            // QA-2431: with no include rule nothing is in scope, so no
            // `[vars]` value fills anywhere: said before anything else.
            if engine.scope().get().is_empty() {
                rows.push(
                    "No include rule in scope yet, so [vars] fill nowhere. \
                     Add one in Scope, or use a [target] table."
                        .to_owned(),
                );
            }
            rows.push("A request uses a variable as {{name}}; it is filled in on send.".to_owned());
            // Where each kind is filled.
            rows.push(
                "[vars] fill in-scope hosts only; [target] tables fill their own origin."
                    .to_owned(),
            );
        }
        for e in entries.iter().take(VARS_SHOWN) {
            let value: String = e.value.chars().take(VAR_VALUE_CHARS).collect();
            let cut = if e.value.chars().count() > VAR_VALUE_CHARS {
                "…"
            } else {
                ""
            };
            let shadowed = if e.shadowed { " · shadowed" } else { "" };
            let reach = match e.scope {
                hexe_core::vars::VarScope::Global | hexe_core::vars::VarScope::Project => {
                    " · scope only"
                }
                _ => " · this origin",
            };
            exact.push(rows.len());
            rows.push(format!(
                "{} = {value}{cut}   ({}{reach}{shadowed})",
                e.name,
                e.scope.label()
            ));
        }
        if entries.len() > VARS_SHOWN {
            rows.push(format!("… {} more", entries.len() - VARS_SHOWN));
        }
        let mut d = crate::dialog::Dialog::confirm(
            ToolId::Transmuter,
            title,
            Vec::new(),
            "R re-reads the variables files · Esc closes".to_owned(),
            "Reload",
            false,
        )
        .with_confirm_key('r')
        .with_cancel("Close");
        // Reading is what the view is for: Enter closes it.
        d.selected = crate::dialog::Button::Cancel;
        d.exact = exact;
        d.message = rows;
        d.warn = warn;
        d.purpose = crate::dialog::Purpose::Vars;
        d.paragraphs = true;
        d.review = true;
        self.arm_dialog(&mut d);
        self.show_dialog(d);
    }

    /// `[ Reload ]` in the Variables view: re-reads both files; the view
    /// opens again with what they hold once the reload has landed
    /// ([`AppState::vars_changed`]).
    pub(crate) fn vars_reload(&mut self) {
        if let Some(engine) = self.engine.as_ref() {
            self.vars_reopen = Some(engine.vars_reloads());
            engine.vars_reload();
            self.toast("Reloading variables…", ToastLevel::Info);
        }
    }

    /// [`EngineNotice::VarsChanged`](crate::engine::EngineNotice): when it is
    /// the notice of the reload the Variables view asked for, the view
    /// opens again with the fresh data (never over another window).
    pub(crate) fn vars_changed(&mut self) {
        let (Some(asked), Some(engine)) = (self.vars_reopen, self.engine.as_ref()) else {
            return;
        };
        if engine.vars_reloads() <= asked {
            return; // an earlier edit's notice
        }
        self.vars_reopen = None;
        if self.overlay.is_none() {
            self.show_vars();
            // QA-2441: never "reloaded" over a file that did not load.
            match vars_broken_toast(self.engine.as_ref()) {
                Some(text) => self.toast(text, ToastLevel::Warn),
                None => self.toast("Variables reloaded", ToastLevel::Info),
            }
        }
    }
}

/// The reload toast when a variables file did not load: its scope and
/// why, in the toast's 48 cells (`project variables.toml failed · line 3,
/// column 8`); `None` when every file loaded.
fn vars_broken_toast(engine: Option<&crate::engine::EngineHandle>) -> Option<String> {
    let (home, why) = engine?.vars_not_loaded().into_iter().next()?;
    let why = vars_reason(&why);
    let why = why.strip_prefix("TOML parse error at ").unwrap_or(&why);
    Some(crate::ui::ellipsize(
        &format!("{} variables.toml failed · {why}", home.label()),
        48,
    ))
}

/// Why a variables file did not load, on one line: a TOML error's
/// position and message without its source excerpt (`TOML parse error at
/// line 3, column 8 · invalid type: integer `1`, expected a string`).
pub(crate) fn vars_reason(why: &str) -> String {
    crate::ui::one_line_reason(why)
}
