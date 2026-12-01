//! Oracle payloads for Ritual (checklist K6): one fresh OAST
//! payload per request, correlated back to the result row.
//!
//! [`PayloadSet::Oracle`](super::PayloadSet::Oracle) is a set
//! like any other for counting and combining (it yields `count` placeholder
//! items, so Sniper, Battering ram, Pitchfork and Cluster bomb plan as
//! usual). The runner's producer replaces each placeholder with a payload
//! minted for that request ([`PayloadMinter::mint`]) *before* processing
//! rules run, so a prefix such as `http://` still applies. Within one
//! request a set mints once (Battering ram puts the same payload in every
//! position); two Oracle sets (Pitchfork, Cluster bomb) mint one each.
//!
//! **Never blocks, never floods.** Payload ids are derived locally from the
//! client key (K1: unguessable, collision-free, no round trip), so minting is
//! a CSPRNG call on the producer's blocking thread. The payload records the
//! Oracle tab lists are written in batches of [`RECORD_BATCH`] (one
//! store transaction each), not one task per request; a batch is cut short
//! when the attack waits longer than [`RECORD_LINGER`] (paused, throttled)
//! and when it stops, so a sent payload is never left unrecorded.
//!
//! **Correlation.** Every [`AttackResult`](super::AttackResult) carries the
//! ids minted for it ([`AttackResult::oracle`](super::AttackResult)),
//! and each payload's note reads `<attack note> · request <n>`, so an
//! interaction names its row in both directions and the note survives a
//! restart with the project's OAST store.

use std::fmt;

use crate::oast::payload::MAX_CUSTOM_DATA_LEN;
use crate::oast::{OastError, Payload, PayloadOptions, PayloadRecord, PollerHandle};

/// Payload records written per store transaction.
pub const RECORD_BATCH: usize = 256;

/// Longest the producer waits for room in the queue before recording the
/// payloads it minted so far (a paused or throttled attack).
pub const RECORD_LINGER: std::time::Duration = std::time::Duration::from_secs(1);

/// What custom data each Oracle payload carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OracleData {
    /// None: the bare payload.
    #[default]
    None,
    /// The 1-based request number (`37`), visible in every interaction.
    RequestNumber,
}

/// A payload set of `count` fresh Oracle payloads (the
/// "Oracle payloads" type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OraclePayloads {
    /// Items in the set (how many times it contributes to the plan).
    pub count: u64,
    /// Custom data per payload.
    pub custom_data: OracleData,
}

impl OraclePayloads {
    /// `count` payloads without custom data.
    pub fn new(count: u64) -> Self {
        Self {
            count,
            custom_data: OracleData::None,
        }
    }

    /// The custom data for request `index` (0-based), if any.
    pub fn custom_for(&self, index: u64) -> Option<String> {
        match self.custom_data {
            OracleData::None => None,
            OracleData::RequestNumber => {
                let n = index.saturating_add(1).to_string();
                // u64 has up to 20 digits; custom data takes at most 16.
                (n.len() <= MAX_CUSTOM_DATA_LEN).then_some(n)
            }
        }
    }
}

/// Mints Oracle payloads for an attack. Implemented by the OAST
/// poller's handle; tests use any in-memory client.
pub trait PayloadMinter: Send + Sync + fmt::Debug {
    /// Whether payloads can be minted now; the reason when not (checked
    /// when the attack is prepared).
    fn ready(&self) -> Result<(), OastError>;

    /// A fresh payload with `custom_data`. Synchronous and local.
    fn mint(&self, custom_data: Option<&str>) -> Result<Payload, OastError>;

    /// Records minted payloads (with their notes) in the background, in one
    /// batch. Must not block.
    fn record(&self, records: Vec<PayloadRecord>);
}

impl PayloadMinter for PollerHandle {
    fn ready(&self) -> Result<(), OastError> {
        if self.has_client() {
            Ok(())
        } else {
            Err(OastError::Unreachable(
                "the oracle client is not registered yet".into(),
            ))
        }
    }

    fn mint(&self, custom_data: Option<&str>) -> Result<Payload, OastError> {
        self.mint_payload(custom_data, PayloadOptions::default())
    }

    fn record(&self, records: Vec<PayloadRecord>) {
        self.record_payloads(records);
    }
}

/// The note a payload minted for request `index` carries:
/// `Ritual #2 · request 37`.
pub fn request_note(note: Option<&str>, index: u64) -> String {
    let n = index.saturating_add(1);
    match note {
        Some(note) if !note.is_empty() => format!("{note} · request {n}"),
        _ => format!("Ritual · request {n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_data_is_the_one_based_request_number() {
        let mut set = OraclePayloads::new(5);
        assert_eq!(set.custom_for(0), None);
        set.custom_data = OracleData::RequestNumber;
        assert_eq!(set.custom_for(0).as_deref(), Some("1"));
        assert_eq!(set.custom_for(36).as_deref(), Some("37"));
        // Too long for custom data: the payload goes without.
        assert_eq!(set.custom_for(u64::MAX - 1), None);
        assert_eq!(
            set.custom_for(9_999_999_999_999_998).as_deref(),
            Some("9999999999999999")
        );
    }

    #[test]
    fn notes_name_the_attack_and_request() {
        assert_eq!(
            request_note(Some("Ritual #2"), 36),
            "Ritual #2 · request 37"
        );
        assert_eq!(request_note(None, 0), "Ritual · request 1");
        assert_eq!(
            request_note(Some(""), u64::MAX),
            format!("Ritual · request {}", u64::MAX)
        );
    }
}
