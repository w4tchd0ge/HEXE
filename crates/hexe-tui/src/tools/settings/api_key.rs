//! Settings › Apprentice › `API key` (AP6, `docs/design/apprentice-driver.md`
//! §7): the one row that is not a `config.toml` key. It shows where the
//! built-in model's key comes from (`set`, `set · from environment`, `not
//! set`), and its editor is a masked field whose text goes straight to the
//! engine's keychain write ([`SettingsApi::set_api_key`]): never written to
//! `config.toml`, never revealable, never in a snapshot, a `Debug` or a log.
//! `Del` (`settings.reset`) removes the keychain entry after a confirm
//! whose default is Cancel; a key from the environment is not removed.

use hexe_core::creds::Secret;

use super::model::Row;
use super::{Settings, SettingsApi};
use crate::action::Action;
use crate::engine::apprentice::{ApprenticeNotice, KeyView};
use crate::engine::{EngineNotice, RequestId};
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::{Handled, ToolCx};

/// The row's label.
pub const LABEL: &str = "API key";

/// The masked field while the key is typed (its buffer is wiped on close).
#[derive(Default)]
pub struct KeyInput {
    /// The typed key (reserved up front, zeroed on close).
    pub line: LineInput,
}

impl std::fmt::Debug for KeyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyInput(<masked>)")
    }
}

impl Drop for KeyInput {
    fn drop(&mut self) {
        self.line.wipe();
    }
}

/// The API key row's state in Settings.
#[derive(Debug, Default)]
pub struct ApiKey {
    /// Where the key comes from, as the engine last said.
    pub view: Option<KeyView>,
    /// The open masked field.
    pub input: Option<KeyInput>,
    /// A keychain write on its way: its request and whether it saves (else
    /// removes).
    pub pending: Option<(RequestId, bool)>,
}

/// What the row says (never the key).
pub fn value_text(view: Option<&KeyView>, endpoint: bool) -> (String, bool) {
    if !endpoint {
        return ("not set · set the model endpoint first".to_owned(), false);
    }
    match view {
        Some(KeyView::Keychain) => ("set".to_owned(), true),
        Some(KeyView::Environment) => ("set · from environment".to_owned(), true),
        Some(KeyView::Checking) => ("checking…".to_owned(), false),
        Some(KeyView::Missing(why)) => (
            format!("not set · {}", crate::apprentice::cards::safe(why, 256)),
            false,
        ),
        Some(KeyView::NotUsed) | None => ("not set · Use API key is off".to_owned(), false),
    }
}

impl Settings {
    /// A model endpoint is configured (the key's keychain account is derived
    /// from it, so there is nothing to save a key for without one).
    pub fn has_model_endpoint(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| c.settings.apprentice.endpoint.is_some())
    }

    /// The row's value (`set`, `not set · …`) and whether a key is there.
    pub fn api_key_value(&self) -> (String, bool) {
        value_text(self.api_key.view.as_ref(), self.has_model_endpoint())
    }

    /// The masked field, if open: its dots and caret column.
    pub fn api_key_input(&self) -> Option<&LineInput> {
        self.api_key.input.as_ref().map(|i| &i.line)
    }

    /// Re-reads where the key comes from (cheap: a status, never the key).
    pub(super) fn refresh_api_key(&mut self, api: Option<&dyn SettingsApi>) {
        if let Some(view) = api.and_then(SettingsApi::api_key) {
            self.api_key.view = Some(view);
        }
    }

    /// `Enter` on the row: opens the masked field.
    pub(super) fn open_api_key(&mut self, cx: &mut ToolCx) {
        // Q8: chapter 7 previews; the keychain is not touched (QA-1931).
        if self.preview {
            cx.toast("Preview · nothing is saved", ToastLevel::Info);
            return;
        }
        if !self.has_model_endpoint() {
            cx.toast(
                "Set the model endpoint first · the key is saved for it",
                ToastLevel::Info,
            );
            return;
        }
        self.api_key.input = Some(KeyInput {
            line: LineInput::secret(),
        });
    }

    /// `Del` on the row: removes the keychain entry of this endpoint, after
    /// a confirm whose default is Cancel (`confirmed` once answered).
    pub(super) fn remove_api_key(
        &mut self,
        confirmed: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        if self.preview {
            cx.toast("Preview · nothing is saved", ToastLevel::Info);
            return;
        }
        if !self.has_model_endpoint() {
            cx.toast("No API key to remove", ToastLevel::Info);
            return;
        }
        if matches!(self.api_key.view, Some(KeyView::Environment)) {
            cx.toast(
                "The key comes from the environment · unset HEXE_APPRENTICE_API_KEY instead",
                ToastLevel::Info,
            );
            return;
        }
        if !confirmed {
            let d = crate::dialog::Dialog::destructive(
                crate::tools::ToolId::Settings,
                "Remove the API key?",
                vec![
                    "It is deleted from the keychain for this model endpoint".to_owned(),
                    "The Apprentice cannot ask this model until you set it again".to_owned(),
                ],
                ("removes it", "keeps it"),
                "Remove key",
                Action::Settings(crate::tools::settings::SettingsCmd::Reset),
            );
            self.questions.ask(&d, super::Pending::RemoveApiKey);
            cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
            return;
        }
        match api.and_then(|a| a.set_api_key(None)) {
            Some(request) => self.api_key.pending = Some((request, false)),
            None => cx.toast("The keychain is not available now", ToastLevel::Warn),
        }
    }

    /// An action while the masked field is open: it takes every key.
    pub(super) fn api_key_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let Some(input) = self.api_key.input.as_mut() else {
            return Handled::No;
        };
        match input.line.handle(action) {
            InputOutcome::Commit => {
                let text = input.line.text().trim().to_owned();
                // Dropping the field wipes its buffer.
                self.api_key.input = None;
                if text.is_empty() {
                    return Handled::Yes;
                }
                match api.and_then(|a| a.set_api_key(Some(Secret::new(text)))) {
                    Some(request) => self.api_key.pending = Some((request, true)),
                    None => cx.toast("The keychain is not available now", ToastLevel::Warn),
                }
            }
            InputOutcome::Cancel => self.api_key.input = None,
            InputOutcome::Edited => {}
            // Every other key stays in the field (nothing reaches a row).
            InputOutcome::Ignored => {
                if matches!(action, Action::Click(_) | Action::DoubleClick(_)) {
                    self.api_key.input = None;
                    return Handled::No;
                }
            }
        }
        Handled::Yes
    }

    /// The engine's notices for the row: the keychain write's answer (a
    /// toast, no secret in it) and the status changes.
    pub(super) fn api_key_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let EngineNotice::Apprentice(n) = notice else {
            return;
        };
        if let ApprenticeNotice::ApiKeySaved(saved) = n {
            if let Some((request, set)) = self.api_key.pending {
                if request == saved.request {
                    self.api_key.pending = None;
                    match (&saved.result, set) {
                        (Ok(()), true) => {
                            cx.toast("API key saved in the keychain", ToastLevel::Success);
                        }
                        (Ok(()), false) => {
                            cx.toast("API key removed from the keychain", ToastLevel::Info);
                        }
                        (Err(why), _) => cx.toast(
                            format!(
                                "API key not saved · {}",
                                crate::apprentice::cards::safe(why, 160)
                            ),
                            ToastLevel::Error,
                        ),
                    }
                }
            }
        }
        self.refresh_api_key(api);
    }

    /// The row is the API key row.
    pub(super) fn on_api_key_row(&self) -> bool {
        matches!(self.selected(), Some(Row::ApiKey))
    }
}
