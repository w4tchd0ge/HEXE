//! `Edit command…` on the Run a tool confirm (PT-G2.3): the typed dialog
//! of the Map's service actions ([`EditCommand`], `docs/ux/map.md` §26),
//! with the fields of the tool's built-in form
//! ([`hexe_core::actions::form_for`]: nmap, ffuf, subfinder, sslscan).
//!
//! The dialog only edits: `Once` (and `Enter` in Raw arguments) builds the
//! run again from the edited arguments through the same adapter and the
//! same scope check as the form's review ([`FormEdit::request`]) and
//! shows the run confirm again, which says the command was edited. `Esc`
//! goes back to the confirm unchanged; `Reset` puts the tool's own
//! arguments back. Nothing runs from the dialog (rule 9). A form's run has
//! no `Save for project`.
//!
//! Playtest F3, `Run again from here…` ([`FromHere`]): on a found URL of
//! an ffuf job's Results, the job runs again from that URL's folder. A
//! job of a service action goes to Target, whose typed dialog opens with
//! the folder as `Start in` (`{path}`); a Run a tool job opens the form
//! again on `<origin><folder>FUZZ`. Both end in the run confirm.

use std::sync::Arc;

use hexe_core::actions::{form_for, FormRun};
use hexe_core::jobs::{JobMeta, JobRequest, JobScope};
use hexe_core::tools::Discovery;
use hexe_core::tools::{Decision, TargetPolicy, Tool, ToolOptions, ToolRunner, ToolTarget};

use super::{capitalised, denied_text, Jobs, JobsPort};
use crate::action::Action;
use crate::toast::ToastLevel;
use crate::tools::target::edit_command::{EditCommand, Outcome};
use crate::tools::{AppRequest, ToolCx};

/// A run of the form: what it is built from, so an edit can build it again.
#[derive(Debug, Clone)]
pub(super) struct FormEdit {
    /// The tool's adapter.
    pub tool: Arc<dyn Tool>,
    /// The checked target.
    pub target: ToolTarget,
    /// What it runs with (`args`: the edited arguments; `None`: the
    /// adapter's own).
    pub opts: ToolOptions,
    /// The arguments were edited (the confirm says so).
    pub edited: bool,
}

impl FormEdit {
    /// Whether the tool has typed options (the confirm offers `Edit
    /// command…`).
    pub fn editable(&self) -> bool {
        form_for(self.tool.id()).is_some()
    }

    /// The job and the target's own verdict (without retargeting
    /// arguments), or why not, as a sentence for the form.
    pub fn request(&self, policy: &dyn TargetPolicy) -> Result<(JobRequest, Decision), String> {
        let prepared = ToolRunner::default()
            .prepare(self.tool.as_ref(), &self.target, &self.opts, policy)
            .map_err(|e| capitalised(&e.to_string()))?;
        if prepared.decision() == Decision::Denied {
            return Err(denied_text(&self.target.values().join(" ")));
        }
        let hosts: Vec<String> = prepared
            .host_decisions()
            .iter()
            .map(|(h, _)| h.clone())
            .collect();
        // The target's own verdict, without any retargeting extra args.
        let own = prepared
            .host_decisions()
            .iter()
            .map(|(_, d)| *d)
            .reduce(Decision::combine)
            .unwrap_or(prepared.decision());
        let mut meta = JobMeta::new(
            self.tool.id(),
            self.tool.id().to_owned(),
            self.target.value(),
            hosts,
            JobScope {
                decision: prepared.decision(),
                overridden: None,
            },
        );
        meta.parser = Some(Arc::clone(&self.tool));
        Ok((JobRequest::new(prepared.spec().clone(), meta), own))
    }

    /// The typed dialog on this run (`None`: no form, or its command does
    /// not read back into the fields).
    pub fn dialog(&self) -> Option<EditCommand> {
        let form = form_for(self.tool.id())?;
        EditCommand::for_form(FormRun::new(
            form,
            Arc::clone(&self.tool),
            self.target.clone(),
            self.opts.clone(),
            None,
            self.tool.id(),
        ))
    }
}

/// A Run a tool confirm whose command can be edited.
#[derive(Debug, Clone)]
pub(super) struct FormAsk {
    /// The vetted job.
    pub request: JobRequest,
    /// The target's own verdict.
    pub own: Decision,
    /// What it was built from.
    pub run: FormEdit,
}

/// The open dialog and the confirm it came from.
#[derive(Debug)]
pub struct Editing {
    /// The dialog.
    pub dialog: Box<EditCommand>,
    /// The confirm to show again.
    ask: Box<FormAsk>,
}

impl Jobs {
    /// `Edit command…` on a form run's confirm: the typed dialog.
    pub(super) fn open_edit(&mut self, ask: FormAsk, cx: &mut ToolCx) {
        match ask.run.dialog() {
            Some(dialog) => {
                self.editing = Some(Editing {
                    dialog: Box::new(dialog),
                    ask: Box::new(ask),
                });
            }
            None => {
                cx.toast(
                    "This command does not fit the tool's fields · run it as shown",
                    ToastLevel::Info,
                );
                self.ask_form_run(ask.request, ask.own, ask.run, cx);
            }
        }
    }

    /// A key or click while the dialog is open.
    pub(super) fn edit_action(
        &mut self,
        action: &Action,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        let outcome = editing.dialog.handle(action);
        let args = match outcome {
            Outcome::Open => return,
            Outcome::Menu(i) => {
                let m = editing.dialog.choices_menu(i);
                cx.request(AppRequest::OpenOverlay(Box::new(
                    crate::app::Overlay::Menu(m),
                )));
                return;
            }
            Outcome::Cancel => {
                if let Some(e) = self.editing.take() {
                    let ask = *e.ask;
                    self.ask_form_run(ask.request, ask.own, ask.run, cx);
                }
                return;
            }
            Outcome::Reset => None,
            Outcome::Once(args, _) | Outcome::Save(Some(args), _) => Some(args),
            Outcome::Save(None, _) => None,
        };
        let Some(e) = self.editing.take() else {
            return;
        };
        let mut run = e.ask.run.clone();
        run.edited = args.is_some();
        run.opts.args = match args {
            Some(args) => {
                let Some(form) = e.dialog.form_run() else {
                    return;
                };
                match form.options_for(&args) {
                    Ok(opts) => opts.args,
                    Err(why) => {
                        cx.toast(format!("Not changed · {}", why.message), ToastLevel::Warn);
                        let ask = *e.ask;
                        self.ask_form_run(ask.request, ask.own, ask.run, cx);
                        return;
                    }
                }
            }
            // Reset: the adapter's own arguments (subfinder's checkbox
            // in the form still says whether `-all` is in them).
            None => self.form.as_ref().and_then(super::form::RunForm::tool_args),
        };
        let Some(port) = port else {
            cx.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        match run.request(port.policy().as_ref()) {
            Ok((request, own)) => self.ask_form_run(request, own, run, cx),
            Err(why) => cx.toast(format!("Not run · {why}"), ToastLevel::Warn),
        }
    }
}

/// What `Run again from here…` runs (playtest F3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromHere {
    /// The job's service action, started in the folder (Target's typed
    /// Edit command opens on it).
    Service(crate::tools::RunFrom),
    /// A Run a tool job: the form again with this target
    /// (`<origin><folder>FUZZ`).
    Form(String),
}

impl Jobs {
    /// What `Run again from here…` runs on the Results cursor, or why it
    /// cannot (the menu's reason).
    pub(crate) fn run_from_here_target(&self) -> Result<FromHere, &'static str> {
        let Some(Discovery::Url { url, .. }) = self.cursor_result() else {
            return Err("not on a found URL");
        };
        let row = self.selected_row().ok_or("no job selected")?;
        if row.tool != "ffuf" {
            return Err("ffuf jobs only");
        }
        let path =
            hexe_core::actions::run_path_of_url(url).ok_or("no usable folder in this URL")?;
        match (row.host_id, row.service_id) {
            (Some(host), Some(service)) if row.action_id != row.tool => {
                Ok(FromHere::Service(crate::tools::RunFrom {
                    action_id: row.action_id.clone(),
                    host,
                    service,
                    path,
                }))
            }
            _ => {
                let origin = origin_of(url).ok_or("no usable folder in this URL")?;
                Ok(FromHere::Form(format!("{origin}{path}FUZZ")))
            }
        }
    }
}

/// `scheme://authority` of `url` (no path, query or fragment).
fn origin_of(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if scheme.is_empty() || end == 0 {
        return None;
    }
    url.get(..scheme.len() + 3 + end)
}
