//! Capture state from the browser (BX6, `docs/ux/hexglass.md` §9; design
//! D4, G4): the bridge's `capture.state` and `credential.offer`.
//!
//! - **`capture.state`** parses the untrusted body
//!   ([`hexe_core::bridge::capture`]), refuses a page out of scope (checked
//!   on its `page_url`, so path rules hold; an empty scope holds nothing
//!   here) and records the capture in the
//!   project's browser-observation store, which counts the endpoints out of
//!   scope and never stores them. The store is saved on the blocking pool;
//!   the world task folds it in (`graph::feed::browser`); the UI gets
//!   [`EngineNotice::BrowserCaptured`] for its toast and the Map. The reply
//!   is `recorded {cookies, storage_keys, endpoints, values,
//!   dropped_out_of_scope}`. No UI answer is waited for: a capture changes
//!   no view, so it is never `busy`.
//! - **`credential.offer`** hands one token to the UI
//!   ([`EngineNotice::BrowserCredential`]), which opens Target ›
//!   Credentials' add form prefilled; **nothing is saved until the operator
//!   saves it** (D4). Replies `pending_operator {name}` once the form is
//!   open, `busy` under anything `Esc` would close first.
//!
//! Neither sends traffic or changes the scope (the bridge invariant).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::bridge::capture::{parse_capture, parse_offer, CaptureError};
use hexe_core::bridge::observations::{ObservationStore, RecordError, Recorded};
use hexe_core::bridge::protocol::{ErrorCode, Request};
use hexe_core::bridge::server::{Answer, Failure};
use hexe_core::creds::Secret;
use hexe_core::scope::{ScopeStatus, UrlParts};
use serde_json::json;

use super::{bad, EngineBridge, OnceReply, GO_ANSWER};
use crate::engine::notice::{EngineNotice, NoticeTx};
use crate::engine::DataPaths;

/// Longest label the credential form is offered (chars).
const MAX_LABEL: usize = 64;

/// A capture HEXE recorded, for the toast and the Map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// The captured origin's host (page-derived, checked; escape it when
    /// shown).
    pub host: String,
    /// What was recorded.
    pub recorded: Recorded,
}

/// What the UI answered a [`CredAsk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredAnswer {
    /// The credential form is open, prefilled: the operator decides.
    Asking,
    /// A dialog, menu or prompt is open: nothing opened.
    Busy,
    /// HEXE has no keychain to keep a secret in: nothing opened.
    NoKeychain,
}

/// `credential.offer` for the UI: a token for Target's credential form.
#[derive(Debug, Clone)]
pub struct CredAsk {
    /// The page's host (checked, lowercased): the form's host hint.
    pub host: String,
    /// The label offered (`token · shop.example`, page-derived, cleaned).
    pub label: String,
    /// The token. Never logged, never drawn.
    pub secret: Secret,
    /// Where the answer goes.
    pub reply: OnceReply<CredAnswer>,
}

/// Opens the project's browser-observation store, off the UI thread; a
/// session with no project keeps one in memory. The warning says why a
/// stored one could not be read (it was set aside, never deleted).
pub(crate) async fn open_observations(
    paths: Option<&DataPaths>,
) -> (Arc<ObservationStore>, Option<String>) {
    let Some(dir) = paths.map(|p| p.project_dir.clone()) else {
        return (Arc::new(ObservationStore::in_memory()), None);
    };
    match tokio::task::spawn_blocking(move || ObservationStore::open(&dir)).await {
        Ok((store, None)) => (Arc::new(store), None),
        Ok((store, Some(e))) => {
            tracing::warn!(error = %e, "Hexglass: browser observations unreadable");
            (
                Arc::new(store),
                Some(format!("Browser captures could not be read · {e}")),
            )
        }
        Err(e) => {
            tracing::warn!(error = %e, "Hexglass: browser observations not opened");
            (Arc::new(ObservationStore::in_memory()), None)
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub(super) fn capture_err(e: CaptureError) -> Failure {
    match e {
        CaptureError::Bad { field, message } => bad(field, message),
        CaptureError::TooLarge => {
            Failure::new(ErrorCode::TooLarge, "the captured values are over 256 KiB")
        }
    }
}

pub(super) fn out_of_scope() -> Failure {
    Failure::new(
        ErrorCode::OutOfScope,
        "out of scope · add the host in HEXE first",
    )
}

/// The label the form is offered: page text without control characters,
/// cut.
fn label(name: &str, host: &str) -> String {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    format!("{clean} · {host}")
        .chars()
        .take(MAX_LABEL)
        .collect()
}

/// Hands `notice` to the UI without waiting long (the toast may be lost
/// when the UI is gone; the capture is recorded either way).
pub(super) async fn tell(ui: &NoticeTx, notice: EngineNotice) {
    let _ = tokio::time::timeout(GO_ANSWER, ui.deliver(notice)).await;
}

impl EngineBridge {
    /// `capture.state`: record what the browser captured (in scope only).
    pub(super) async fn capture(&self, req: &Request) -> Result<Answer, Failure> {
        let capture = parse_capture(&req.body).map_err(capture_err)?;
        self.need_project()?;
        let scope = self.handle.scope().get();
        let store = &self.handle.inner.observations;
        let rec: Recorded = store
            .record(&capture, &scope, now_ms())
            .map_err(|RecordError::OutOfScope| out_of_scope())?;
        if let Err(e) = store.save().await {
            tracing::warn!(error = %e, "Hexglass: a capture could not be saved");
            return Err(Failure::new(
                ErrorCode::Internal,
                "the capture could not be saved · see HEXE's log",
            ));
        }
        tracing::info!(
            cookies = rec.cookies,
            storage_keys = rec.storage_keys,
            endpoints = rec.endpoints,
            dropped = rec.dropped_out_of_scope,
            values = rec.values,
            "Hexglass: the browser captured a page's state"
        );
        tell(
            &self.handle.inner.ui,
            EngineNotice::BrowserCaptured(Box::new(Captured {
                host: capture.origin.host.clone(),
                recorded: rec,
            })),
        )
        .await;
        Ok((
            "recorded",
            json!({
                "cookies": rec.cookies,
                "storage_keys": rec.storage_keys,
                "endpoints": rec.endpoints,
                "values": rec.values,
                "dropped_out_of_scope": rec.dropped_out_of_scope,
            }),
        ))
    }

    /// `credential.offer`: Target's credential form, prefilled; the
    /// operator saves it or not.
    pub(super) async fn offer(&self, req: &Request) -> Result<Answer, Failure> {
        let offer = parse_offer(&req.body).map_err(capture_err)?;
        self.need_project()?;
        let o = &offer.origin;
        // The page the token was read on, so a path rule holds HEXE-side.
        let p = &offer.page;
        let parts = UrlParts::new(p.scheme, &p.host, p.port, &p.target);
        if self.handle.scope().get().url_status(&parts) != ScopeStatus::InScope {
            return Err(out_of_scope());
        }
        let (reply, answer) = OnceReply::new();
        let notice = EngineNotice::BrowserCredential(Box::new(CredAsk {
            host: o.host.clone(),
            label: label(&offer.name, &o.host),
            secret: Secret::new(offer.value.clone()),
            reply,
        }));
        match self.ask_ui(notice, answer).await? {
            CredAnswer::Asking => {
                tracing::info!(
                    from = offer.from.as_str(),
                    "Hexglass: the browser offered a token for a credential"
                );
                Ok(("pending_operator", json!({ "name": offer.name })))
            }
            CredAnswer::Busy => Err(Failure::new(
                ErrorCode::Busy,
                "HEXE is busy · close its dialog first",
            )),
            CredAnswer::NoKeychain => Err(Failure {
                code: ErrorCode::Internal,
                message: "HEXE has no keychain for the secret".into(),
                detail: json!({ "why": "no_keychain" }),
            }),
        }
    }
}

#[cfg(test)]
#[path = "bridge_capture_tests.rs"]
mod tests;
