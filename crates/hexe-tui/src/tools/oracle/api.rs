//! What the Oracle tool needs from the engine, as a trait so state
//! tests can answer with a fake ([`EngineHandle`] is the real one).

use hexe_core::oast::{OastError, Payload, PayloadId};

use crate::engine::{EngineHandle, OastAnswer};

/// Oracle operations.
pub trait OracleApi {
    /// A fresh payload (synchronous: ids are local), recorded with `note`.
    fn generate(&self, custom: Option<&str>, note: Option<String>) -> Result<Payload, OastError>;
    /// Polls now; the outcome arrives as an `OastPolled` heartbeat.
    fn poll_now(&self);
    /// Sets or clears a payload's note (fire and forget).
    fn set_note(&self, id: PayloadId, note: Option<String>);
    /// Answers Oracle question `id` ([`EngineNotice::OastConsent`](crate::engine::EngineNotice::OastConsent)).
    fn consent(&self, id: u64, answer: OastAnswer);
    /// Asks again what was answered with a no.
    fn ask_again(&self);
    /// Starts a new client (the destructive dialog was confirmed).
    fn reset_client(&self);
}

impl OracleApi for EngineHandle {
    fn generate(&self, custom: Option<&str>, note: Option<String>) -> Result<Payload, OastError> {
        self.oast_generate_payload_noted(custom, note)
    }

    fn poll_now(&self) {
        self.oast_poll_now();
    }

    fn set_note(&self, id: PayloadId, note: Option<String>) {
        self.oast_set_note(id, note);
    }

    fn ask_again(&self) {
        self.oast_ask_again();
    }

    fn consent(&self, id: u64, answer: OastAnswer) {
        self.oast_consent(id, answer);
    }

    fn reset_client(&self) {
        self.oast_reset_client();
    }
}
