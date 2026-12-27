//! Typed options of the tools a form starts (PT-G2.3, playtest H2): the
//! Run a tool form (Jobs) and "Scan with nmap…" (the Map) open the same
//! "Edit command" dialog service actions have, with fields from
//! `assets/forms.default.toml` (`[[forms]]`, `[[forms.options]]`, the
//! option rules of `[[actions.options]]`).
//!
//! A form's run goes through the tool's adapter ([`Tool::command`]), not
//! an action template: the options fill the part of the command
//! [`ToolOptions::args`] replaces (nmap `-sV -T4 --top-ports 1000`,
//! subfinder `-all`), and the adapter keeps the rest (the target, ffuf's
//! `-u`/`-w`, nmap's `-oX {output_file}`). The dialog's argument list is still a
//! template, so a typed value is literal (its braces doubled) and Raw
//! arguments read as in an action edit; [`FormRun::options_for`] turns
//! it into the literal argv (no placeholder is available here), checked
//! by the tool's edit rules with the form's own arguments and its enum
//! profiles as the definition.
//!
//! **Preview = argv.** [`FormRun::preview`] is the words of the very
//! [`CommandSpec`] the adapter builds for the run ([`FormRun::spec`]);
//! the run is prepared from the same [`ToolOptions`] by
//! [`crate::tools::ToolRunner::prepare`], which calls the same
//! [`Tool::command`], so the dialog, the confirm and the job agree word
//! for word. Nothing here runs anything: the confirm (scope included)
//! stays the only way to start the job.

use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use toml::Spanned;

use super::def::{ActionConfigError, ArgsError, MAX_ARGS};
use super::options::{unescape_braces, OptionSet, RawOption};
use super::prepare::Preview;
use crate::tools::{CommandSpec, Tool, ToolOptions, ToolTarget, NMAP_PORT_ARGS};

/// The built-in form definitions.
pub const DEFAULT_FORMS_TOML: &str = include_str!("../../assets/forms.default.toml");

/// Most `[[forms]]` entries.
const MAX_FORMS: usize = 16;

/// The typed options of one tool's form run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormDef {
    /// The tool id (`nmap`): the adapter the form runs.
    pub tool: String,
    /// What the dialog's title calls it.
    pub label: String,
    /// The adapter's own arguments (what runs when nothing is edited).
    pub args: Vec<String>,
    /// The fields.
    pub options: OptionSet,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    forms: Option<Spanned<Vec<RawForm>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawForm {
    tool: Spanned<String>,
    label: Spanned<String>,
    args: Spanned<Vec<String>>,
    #[serde(default)]
    options: Option<Spanned<Vec<RawOption>>>,
}

/// Parses the `[[forms]]` entries of a TOML document (other keys are
/// ignored). Errors carry the line and column of the offending value.
pub fn parse_forms(text: &str) -> Result<Vec<FormDef>, ActionConfigError> {
    let file: RawFile = toml::from_str(text).map_err(|e| {
        let offset = e.span().map_or(0, |s| s.start);
        let message = e
            .message()
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("invalid TOML")
            .to_owned();
        ActionConfigError::at(text, offset, message)
    })?;
    let Some(list) = file.forms else {
        return Ok(Vec::new());
    };
    if list.get_ref().len() > MAX_FORMS {
        return Err(ActionConfigError::at(
            text,
            list.span().start,
            format!("more than {MAX_FORMS} [[forms]] entries"),
        ));
    }
    let mut out: Vec<FormDef> = Vec::new();
    for raw in list.into_inner() {
        let at = |span: std::ops::Range<usize>, msg: String| {
            ActionConfigError::at(text, span.start, msg)
        };
        let tool = raw.tool.get_ref().clone();
        if !super::def::valid_id(&tool) {
            return Err(at(raw.tool.span(), "a form's tool is a tool id".into()));
        }
        if out.iter().any(|f| f.tool == tool) {
            return Err(at(raw.tool.span(), format!("duplicate form `{tool}`")));
        }
        let label = raw.label.get_ref().clone();
        if label.trim().is_empty()
            || label.chars().count() > 64
            || label.chars().any(char::is_control)
        {
            return Err(at(raw.label.span(), "a label is 1-64 characters".into()));
        }
        let args_span = raw.args.span();
        let args = raw.args.into_inner();
        if args.len() > MAX_ARGS {
            return Err(at(args_span, format!("at most {MAX_ARGS} arguments")));
        }
        for a in &args {
            let literal = super::template::Element::parse(a)
                .ok()
                .and_then(|_| unescape_braces(a));
            if literal.as_deref() != Some(a.as_str()) {
                return Err(at(
                    args_span.clone(),
                    format!("`{a}`: a form's args are literal (no placeholders or braces)"),
                ));
            }
        }
        let options = match raw.options {
            Some(o) => {
                let span = o.span();
                super::options::convert_options_with(
                    o.into_inner(),
                    span,
                    &tool,
                    &args,
                    None,
                    None,
                    true,
                )
                .map_err(|(span, why)| at(span, why))?
            }
            None => OptionSet::default(),
        };
        out.push(FormDef {
            tool,
            label,
            args,
            options,
        });
    }
    Ok(out)
}

/// The built-in forms, parsed once. A definition that does not load
/// (a test keeps them loading) leaves the forms without typed options.
pub fn builtin_forms() -> &'static [Arc<FormDef>] {
    static FORMS: OnceLock<Vec<Arc<FormDef>>> = OnceLock::new();
    FORMS.get_or_init(|| match parse_forms(DEFAULT_FORMS_TOML) {
        Ok(forms) => forms.into_iter().map(Arc::new).collect(),
        Err(e) => {
            tracing::error!(error = %e, "built-in tool forms do not load");
            Vec::new()
        }
    })
}

/// The built-in form of tool `tool`, if it has typed options.
pub fn form_for(tool: &str) -> Option<Arc<FormDef>> {
    builtin_forms()
        .iter()
        .find(|f| f.tool == tool && !f.options.is_empty())
        .cloned()
}

impl FormDef {
    /// What the edit rules take as the definition's own arguments: its
    /// `args` and every profile its enums name.
    pub fn vouched(&self) -> Vec<String> {
        let mut out = self.args.clone();
        out.extend(self.options.enum_args());
        out
    }

    /// The arguments the adapter of `tool` runs for `target` when
    /// nothing is edited: [`Self::args`], except nmap on a target that
    /// names its port (`-sV -T4`, the port as `-p`; QA-2980).
    pub fn default_args(&self, target: &ToolTarget) -> Vec<String> {
        if self.tool == "nmap" && target.ports().iter().any(Option::is_some) {
            return NMAP_PORT_ARGS.iter().map(|a| (*a).to_owned()).collect();
        }
        self.args.clone()
    }
}

/// Doubles the braces of literal arguments: the template the dialog
/// reads back.
pub fn template_of(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| super::options::escape_braces(a))
        .collect()
}

/// One form run being edited: the adapter, its target and the options
/// it runs with. Plain data; nothing runs from it.
#[derive(Debug, Clone)]
pub struct FormRun {
    /// The form.
    pub form: Arc<FormDef>,
    /// The adapter.
    tool: Arc<dyn Tool>,
    /// The checked target.
    target: ToolTarget,
    /// Everything but the arguments (binary, wordlist, output file).
    opts: ToolOptions,
    /// The template the run starts from (what the dialog reads back).
    args_text: Vec<String>,
    /// What `Reset` puts back (literal).
    default_args: Vec<String>,
    /// The edit rules' tool names.
    rules: Vec<String>,
    /// What the dialog's title names (`nmap: Quick (top 1000)`).
    label: String,
}

impl FormRun {
    /// A run of `form` with `tool` on `target`; `opts.args` is the
    /// command it starts from (`None`: the adapter's own, see
    /// [`FormDef::default_args`]), `default_args` what `Reset` restores
    /// (`None`: the adapter's own). No file system access: the UI thread
    /// may build it.
    pub fn new(
        form: Arc<FormDef>,
        tool: Arc<dyn Tool>,
        target: ToolTarget,
        opts: ToolOptions,
        default_args: Option<Vec<String>>,
        label: impl Into<String>,
    ) -> Self {
        let own = form.default_args(&target);
        let start = opts.args.clone().unwrap_or_else(|| own.clone());
        let rules = super::edit_rules::rule_names(&form.tool, None);
        Self {
            args_text: template_of(&start),
            default_args: default_args.unwrap_or(own),
            opts: ToolOptions { args: None, ..opts },
            tool,
            target,
            rules,
            label: label.into(),
            form,
        }
    }

    /// The template the run starts from.
    pub fn args_text(&self) -> &[String] {
        &self.args_text
    }

    /// What `Reset` restores, as a template.
    pub fn default_args(&self) -> Vec<String> {
        template_of(&self.default_args)
    }

    /// What the dialog's title names.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The target as typed (`10.0.0.0/28`, `https://a.test/FUZZ`).
    pub fn target_label(&self) -> String {
        self.target.values().join(" ")
    }

    /// The target.
    pub fn target(&self) -> &ToolTarget {
        &self.target
    }

    /// The adapter.
    pub fn tool(&self) -> &Arc<dyn Tool> {
        &self.tool
    }

    /// The literal arguments of template `args` (one string per element),
    /// checked: element rules, no placeholder, the tool's edit rules with
    /// the form's arguments and profiles as its own.
    pub fn literal(&self, args: &[String]) -> Result<Vec<String>, ArgsError> {
        if args.len() > MAX_ARGS {
            return Err(ArgsError {
                index: None,
                message: format!("a command has at most {MAX_ARGS} arguments"),
            });
        }
        let mut out = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            let parsed = super::template::Element::parse(a).map_err(|e| ArgsError {
                index: Some(i),
                message: e.message,
            })?;
            let literal = unescape_braces(a).filter(|_| parsed.placeholders().next().is_none());
            let Some(literal) = literal else {
                return Err(ArgsError {
                    index: Some(i),
                    message: "no placeholders in this command (write {{ and }} for braces)".into(),
                });
            };
            out.push(literal);
        }
        if let Some(i) = out
            .iter()
            .position(|a| names_unchecked_host(&self.form.tool, a))
        {
            return Err(ArgsError {
                index: Some(i),
                message: "the form checks only its target's scope: set an SNI name from the Map's service".into(),
            });
        }
        let vouched = self.form.vouched();
        for tool in &self.rules {
            if let Some((index, message)) = super::edit_rules::refused(tool, &out, &vouched) {
                return Err(ArgsError { index, message });
            }
        }
        Ok(out)
    }

    /// The options a run of template `args` uses.
    pub fn options_for(&self, args: &[String]) -> Result<ToolOptions, ArgsError> {
        Ok(ToolOptions {
            args: Some(self.literal(args)?),
            ..self.opts.clone()
        })
    }

    /// The exact command template `args` runs as: the adapter's.
    pub fn spec(&self, args: &[String]) -> Result<CommandSpec, ArgsError> {
        let opts = self.options_for(args)?;
        self.tool
            .command(&self.target, &opts)
            .map_err(|e| ArgsError {
                index: None,
                message: e.to_string(),
            })
    }

    /// The "Edit command" preview of template `args`: the words of
    /// [`Self::spec`], as the run confirm shows them.
    pub fn preview(&self, args: &[String]) -> Result<Preview, ArgsError> {
        let spec = self.spec(args)?;
        Ok(Preview {
            program: spec.env.len(),
            words: spec.words(),
        })
    }
}

/// Whether `arg` names a host the form's scope check does not see
/// (sslscan's `--sni-name`: a service action's confirm checks it, the Run
/// a tool form only checks its target).
fn names_unchecked_host(tool: &str, arg: &str) -> bool {
    let body = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'));
    let name = body.map(|b| b.split_once('=').map_or(b, |(n, _)| n));
    tool == "sslscan" && name == Some("sni-name")
}

#[cfg(test)]
mod tests;
