//! What the Oracle tool needs from the engine, as a trait so state
//! tests can answer with a fake ([`EngineHandle`] is the real one).

use hexe_core::oast::{OastError, OastQuery, OastSeq, Payload, PayloadId};

use crate::engine::{EngineHandle, RequestId};

/// Oracle operations. Query-like calls return at once with a
/// [`RequestId`]; the answer arrives later as an engine notice carrying it
/// (`OastPage`, `OastCount`, `OastRecord`, `OastPayloads`,
/// `OastPayloadRecords`).
pub trait OracleApi {
    /// A fresh payload (synchronous: ids are local), recorded with `note`.
    fn generate(&self, custom: Option<&str>, note: Option<String>) -> Result<Payload, OastError>;
    /// Polls now; the outcome arrives as an `OastPolled` heartbeat.
    fn poll_now(&self);
    /// One page of stored interactions.
    fn query(&self, query: OastQuery) -> RequestId;
    /// Interactions matching `query`'s filters.
    fn count(&self, query: OastQuery) -> RequestId;
    /// One interaction with its details.
    fn load(&self, seq: OastSeq) -> RequestId;
    /// Recorded payloads with their hit counts, newest first.
    fn payloads(&self) -> RequestId;
    /// The records of payloads `ids` (notes of payloads outside the list's
    /// page, QA-111).
    fn records(&self, ids: Vec<PayloadId>) -> RequestId;
    /// Sets or clears a payload's note (fire and forget).
    fn set_note(&self, id: PayloadId, note: Option<String>);
    /// Answers the privacy notice.
    fn consent(&self, accept: bool);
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

    fn query(&self, query: OastQuery) -> RequestId {
        self.query_oast(query)
    }

    fn count(&self, query: OastQuery) -> RequestId {
        self.count_oast(query)
    }

    fn load(&self, seq: OastSeq) -> RequestId {
        self.load_oast(seq)
    }

    fn payloads(&self) -> RequestId {
        self.oast_payloads(0, 0)
    }

    fn records(&self, ids: Vec<PayloadId>) -> RequestId {
        self.oast_payload_records(ids)
    }

    fn set_note(&self, id: PayloadId, note: Option<String>) {
        self.oast_set_note(id, note);
    }

    fn consent(&self, accept: bool) {
        self.oast_consent(accept);
    }

    fn reset_client(&self) {
        self.oast_reset_client();
    }
}
