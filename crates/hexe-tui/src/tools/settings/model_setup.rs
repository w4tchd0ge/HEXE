//! Settings › Apprentice: setting the built-in model up without leaving
//! Settings (playtest #9, QA-2323).
//!
//! - Endpoint and model can be entered in either order: half set up is a
//!   quiet `needs a model` / `needs an endpoint` note under the Model row
//!   ([`crate::config::ApprenticeConfig::setup_note`]), never a loader
//!   warning (a warning failed the dry run of whichever came first).
//! - `[ Test connection ]` lists the server's models off the UI thread over
//!   the driver's own endpoint rules ([`SettingsApi::test_model`]); each id
//!   it lists is a `[ Use <id> ]` row that writes `[apprentice] model`
//!   through the ordinary Settings write.
//! - `[ Start · Tier 1 ]`, `[ Start · Tier 2… ]` and `[ Stop ]` run the
//!   palette's own actions; Tier 2 asks first (Cancel the default).
//!
//! No secret is ever written to `config.toml`: the API key stays in its
//! keychain row.

use super::actions::ButtonId;
use super::model::{Row, Val};
use super::{Origin, Pending, Settings, SettingsApi};
use crate::action::Action;
use crate::apprentice::ApprenticeCmd;
use crate::config::schema;
use crate::dialog::{Button, Dialog};
use crate::engine::apprentice::ApprenticeNotice;
use crate::engine::{EngineNotice, RequestId};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx, ToolId};

/// Most `[ Use <id> ]` rows shown.
pub const MAX_PICKS: usize = 8;

/// Label of the Test connection row.
pub const TEST_CONNECTION: &str = "[ Test connection ]";
/// Label of the Tier 1 start row (runs `apprentice.start`).
pub const START_TIER1: &str = "[ Start · Tier 1, read-only ]";
/// Label of the Tier 2 start row (asks, then runs `apprentice.start_tier2`).
pub const START_TIER2: &str = "[ Start · Tier 2, scope-caged send… ]";
/// Label of the stop row (runs `apprentice.halt`).
pub const STOP: &str = "[ Stop ]";

/// The last Test connection.
#[derive(Debug, Default)]
pub struct ModelProbe {
    /// The request on its way.
    pub pending: Option<RequestId>,
    /// The endpoint the answer is about.
    pub endpoint: String,
    /// The model ids, or why not.
    pub result: Option<Result<Vec<String>, String>>,
}

impl ModelProbe {
    /// The model ids of a successful test.
    pub fn models(&self) -> &[String] {
        match &self.result {
            Some(Ok(m)) => m,
            _ => &[],
        }
    }
}

/// The rows under `[apprentice] model`: the setup note or the last test,
/// the Test connection button and a pick per listed model.
pub(super) fn after_model_rows(t: &Settings, out: &mut Vec<Row>) {
    let a = t.config.as_ref().map(|c| &c.settings.apprentice);
    let note = |text: String, warn: bool| Row::Note { text, warn };
    if t.model_probe.pending.is_some() {
        out.push(note("testing the connection…".to_owned(), false));
    } else {
        match &t.model_probe.result {
            Some(Ok(m)) if m.is_empty() => out.push(note(
                format!(
                    "✓ {} answers · it lists no models · type the model id",
                    t.model_probe.endpoint
                ),
                false,
            )),
            Some(Ok(m)) => out.push(note(
                format!(
                    "✓ {} answers · {} model{} · pick one below",
                    t.model_probe.endpoint,
                    m.len(),
                    if m.len() == 1 { "" } else { "s" }
                ),
                false,
            )),
            Some(Err(why)) => out.push(note(format!("✗ {why}"), true)),
            None => {
                if let Some(n) = a.and_then(crate::config::ApprenticeConfig::setup_note) {
                    out.push(note(
                        format!("Built-in model {n} · it stays off until both are set"),
                        false,
                    ));
                }
            }
        }
    }
    out.push(Row::Button(ButtonId::TestModel, TEST_CONNECTION));
    for i in 0..t.model_probe.models().len().min(MAX_PICKS) {
        let i = u8::try_from(i).unwrap_or(u8::MAX);
        out.push(Row::Button(ButtonId::UseModel(i), ""));
    }
}

/// The server rows at the end of the section.
pub(super) fn server_rows(out: &mut Vec<Row>) {
    out.push(Row::Blank);
    out.push(Row::Heading("Server"));
    out.push(Row::Button(ButtonId::ApprenticeStart, START_TIER1));
    out.push(Row::Button(ButtonId::ApprenticeStartTier2, START_TIER2));
    out.push(Row::Button(ButtonId::ApprenticeStop, STOP));
}

/// What a `[ Use <id> ]` row says.
pub(super) fn pick_label(t: &Settings, i: u8) -> String {
    t.model_probe
        .models()
        .get(usize::from(i))
        .map(|m| format!("[ Use {} ]", super::model::escape(m)))
        .unwrap_or_default()
}

impl Settings {
    /// `[ Test connection ]`: the endpoint as set (with or without a model).
    pub(super) fn test_model(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(a) = self.config.as_ref().map(|c| c.settings.apprentice.clone()) else {
            return;
        };
        let mut cfg = crate::app::driver_config(&a);
        if cfg.endpoint.is_none() && !a.secret_in_config {
            cfg.endpoint = a.parsed_endpoint().and_then(Result::ok);
        }
        if cfg.endpoint.is_none() {
            let why = match a.parsed_endpoint() {
                Some(Err(e)) => format!("the endpoint does not parse · {e}"),
                _ => "set the model endpoint first".to_owned(),
            };
            self.model_probe.result = Some(Err(why));
            return;
        }
        match api.and_then(|api| api.test_model(cfg)) {
            Some(request) => {
                self.model_probe.pending = Some(request);
                self.model_probe.result = None;
            }
            None => cx.toast("The engine is not running yet", ToastLevel::Warn),
        }
    }

    /// `[ Use <id> ]`: writes `[apprentice] model` like typing it would.
    pub(super) fn use_model(&mut self, i: u8, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(id) = self.model_probe.models().get(usize::from(i)).cloned() else {
            return;
        };
        let Some(setting) = schema::find(&["apprentice"], "model") else {
            return;
        };
        let write = self.write_value(setting, &Val::Str(id.clone()), Origin::Input(id));
        let _ = self.commit(write, api, cx);
    }

    /// `[ Start · Tier 2… ]`: the deliberate opt-in asks first.
    pub(super) fn ask_tier2(&mut self, cx: &mut ToolCx) {
        let mut d = Dialog::confirm(
            ToolId::Settings,
            "Start the Apprentice at Tier 2?",
            vec![
                "It can send requests to the target: only inside your project scope, and every state-changing request waits for you.".to_owned(),
                "Tier 1 (read-only) never sends.".to_owned(),
            ],
            "Y starts Tier 2 · Enter or Esc cancels".to_owned(),
            "Start Tier 2",
            false,
        )
        .sized_to_content();
        d.paragraphs = true;
        d.selected = Button::Cancel;
        self.questions.ask(&d, Pending::StartTier2);
        cx.request(AppRequest::Confirm(Box::new(d)));
    }

    /// The Tier 2 confirm's answer.
    pub(super) fn tier2_answered(&mut self, confirmed: bool, cx: &mut ToolCx) {
        if confirmed {
            cx.request(AppRequest::Run(Box::new(Action::Apprentice(
                ApprenticeCmd::StartTier2,
            ))));
        }
    }

    /// The answer of a Test connection.
    pub(super) fn model_notice(&mut self, notice: &EngineNotice) {
        let EngineNotice::Apprentice(ApprenticeNotice::ModelsProbed(p)) = notice else {
            return;
        };
        if self.model_probe.pending != Some(p.request) {
            return;
        }
        self.model_probe.pending = None;
        self.model_probe.endpoint = p.endpoint.clone();
        self.model_probe.result = Some(p.result.clone());
        self.clamp_row();
    }

    /// The test is about the endpoint it tried: a new endpoint forgets it.
    pub(super) fn model_config_changed(&mut self) {
        let now = self
            .config
            .as_ref()
            .and_then(|c| c.settings.apprentice.parsed_endpoint())
            .and_then(Result::ok)
            .map(|e| e.label());
        if self.model_probe.pending.is_none()
            && self.model_probe.result.is_some()
            && now.as_deref() != Some(self.model_probe.endpoint.as_str())
        {
            self.model_probe = ModelProbe::default();
        }
    }
}
