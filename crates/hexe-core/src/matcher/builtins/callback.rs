//! `callback` — an out-of-band interaction carries the injected token (spec §5).
//!
//! The only matcher with an external dependency: it reads the already-correlated
//! OAST signals on the context (built from
//! [`oast::Interaction`](crate::oast::Interaction) by the check runner, which
//! owns correlation). It never holds an OAST handle itself (isolation). An OOB
//! hit is a strong, near-certain signal; its absence is *inconclusive*, never
//! "safe" — a miss here just means lower channels decide.

use crate::matcher::ctx::{MatchCtx, OastSignal, OobChannel};
use crate::matcher::hit::{HitRecord, SetSummary};
use crate::matcher::util::find_bytes;
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

/// The `callback` matcher.
#[derive(Debug, Clone)]
pub struct CallbackMatcher {
    meta: MatcherMeta,
    channels: Vec<OobChannel>,
}

impl CallbackMatcher {
    /// A callback matcher accepting interactions over `channels` (dns/http).
    pub fn new(channels: Vec<OobChannel>) -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.callback", "OOB callback", MatcherKind::Callback),
            channels,
        }
    }

    /// The default callback matcher: both DNS and HTTP channels.
    pub fn default_instance() -> Self {
        Self::new(vec![OobChannel::Dns, OobChannel::Http])
    }

    fn accepts(&self, channel: OobChannel) -> bool {
        self.channels.contains(&channel)
    }

    /// True if `signal` carries the probe's token. When the context minted a
    /// `callback_token`, the signal must carry it (its correlated token equals
    /// it, or it appears in the raw observable). Without a minted token the
    /// signal is trusted as already-correlated by the runner.
    fn carries_token(&self, signal: &OastSignal, token: Option<&str>) -> bool {
        match token {
            None => true,
            Some("") => true,
            Some(tok) => {
                signal.token == tok || find_bytes(&signal.observed, tok.as_bytes()).is_some()
            }
        }
    }
}

impl Matcher for CallbackMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let token = ctx.callback_token.as_deref();
        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        let mut hits = 0usize;
        for signal in &ctx.oast {
            if !self.accepts(signal.channel) {
                continue;
            }
            if !self.carries_token(signal, token) {
                continue;
            }
            hits += 1;
            if let Some(txn) = signal.txn {
                evidence.touch_txn(txn);
            }
        }
        let matched = hits > 0;
        // OOB confirmation is near-certain.
        let confidence = if matched { 0.95 } else { 0.0 };
        if matched {
            evidence.set_summary = Some(SetSummary {
                total: ctx.oast.len(),
                matched: hits,
                note: Some(format!("{hits} correlated OOB interaction(s)")),
            });
        }
        Verdict::new(self.meta.id.clone(), matched, confidence, evidence)
    }
}
