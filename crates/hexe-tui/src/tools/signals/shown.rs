//! What a message pane of the Signals view shows, and its load: a history
//! row's exchange, an Oracle callback or a browser sighting. One [`Shown`]
//! per pane; the bytes load off the UI thread.
//!
//! A row that is gone, or that no longer carries the token, is
//! [`Load::Gone`]: the pane says so from what the link recorded and never
//! shows a different request.

use std::ops::Range;

use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryRecord};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::Target;
use hexe_core::oast::store::OastSeq;
use hexe_core::oast::{InteractionKind, PayloadId, StoredInteraction};

use crate::engine::{EngineNotice, RequestId};
use crate::tools::oracle::{self, Oracle};
use crate::tools::ToolCx;
use crate::ui::roles::message::{Exchange, Pane, VIEW_CAP};

/// What the pane is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Subject {
    /// Nothing to show.
    #[default]
    Nothing,
    /// A history row, the token at `span` of its `side`.
    Exchange {
        /// The row.
        entry: HistoryId,
        /// The payload the request must still carry.
        payload: Option<PayloadId>,
        /// The side the token is on.
        side: Side,
        /// Where it stands there.
        span: Range<usize>,
    },
    /// An Oracle interaction.
    Callback(OastSeq),
    /// A sighting in HEXE's browser, by its number.
    Sighting(u64),
}

/// How far the load is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Load {
    /// Nothing was asked for.
    #[default]
    Idle,
    /// Asked for, not here yet.
    Loading,
    /// The panes hold it.
    Ready,
    /// The row or record is not there any more.
    Gone,
    /// The store could not be read.
    Failed(String),
}

/// One message pane's subject, load and viewers.
#[derive(Debug, Default)]
pub struct Shown {
    /// What it is about.
    pub subject: Subject,
    /// The response (answer) side is shown.
    pub response: bool,
    /// The load.
    pub load: Load,
    request: Option<RequestId>,
    record: Option<Box<HistoryRecord>>,
    callback: Option<StoredInteraction>,
    first: Option<Pane>,
    second: Option<Pane>,
}

impl Shown {
    /// Shows `subject`; asks the engine for it unless it is here already.
    pub fn show(&mut self, subject: Subject, cx: &ToolCx) {
        let waits = self.load == Load::Loading && self.request.is_none();
        if self.subject == subject && !waits {
            return;
        }
        let same_row = match (&self.subject, &subject) {
            (
                Subject::Exchange {
                    entry: a,
                    payload: p,
                    ..
                },
                Subject::Exchange {
                    entry: b,
                    payload: q,
                    ..
                },
            ) => a == b && p == q && self.record.is_some(),
            _ => false,
        };
        self.subject = subject;
        self.response = matches!(
            self.subject,
            Subject::Exchange {
                side: Side::Response,
                ..
            }
        );
        if same_row {
            // Another place in the same exchange.
            self.mark();
            return;
        }
        self.request = None;
        self.record = None;
        self.callback = None;
        self.first = None;
        self.second = None;
        let (load, request) = match &self.subject {
            Subject::Nothing => (Load::Idle, None),
            Subject::Sighting(_) => (Load::Ready, None),
            Subject::Exchange { entry, payload, .. } => (
                Load::Loading,
                cx.engine()
                    .map(|e| e.signal_exchange(*entry, payload.clone())),
            ),
            Subject::Callback(seq) => (Load::Loading, cx.engine().map(|e| e.load_oast(*seq))),
        };
        self.load = load;
        self.request = request;
    }

    /// Takes the answer to its own request.
    pub fn on_engine(&mut self, notice: &EngineNotice) {
        for p in [self.first.as_mut(), self.second.as_mut()]
            .into_iter()
            .flatten()
        {
            p.on_engine(notice);
        }
        match notice {
            EngineNotice::SignalExchange { request, result } if self.request == Some(*request) => {
                self.request = None;
                match result {
                    Ok(Some(r)) => self.take_record(r.clone()),
                    Ok(None) => self.load = Load::Gone,
                    Err(e) => self.load = Load::Failed(e.clone()),
                }
            }
            EngineNotice::OastRecord { request, result } if self.request == Some(*request) => {
                self.request = None;
                match result {
                    Ok(Some(r)) => self.take_callback(r),
                    Ok(None) => self.load = Load::Gone,
                    Err(e) => self.load = Load::Failed(e.clone()),
                }
            }
            _ => {}
        }
    }

    /// The loaded history row.
    pub fn take_record(&mut self, record: Box<HistoryRecord>) {
        let viewer = |m: &HttpMessage| {
            let mut p = Pane::viewer();
            p.set_message(m);
            p
        };
        self.first = Some(viewer(&record.request));
        self.second = record.response.as_ref().map(viewer);
        self.record = Some(record);
        self.load = Load::Ready;
        self.mark();
    }

    /// The loaded interaction.
    pub fn take_callback(&mut self, record: &StoredInteraction) {
        (self.first, self.second) = oracle::load(record);
        self.callback = Some(record.clone());
        self.load = Load::Ready;
    }

    /// Marks the token where the subject says it stands; the pane scrolls
    /// it into view once drawn.
    fn mark(&mut self) {
        let Subject::Exchange { side, span, .. } = &self.subject else {
            return;
        };
        let span = Span::new(span.start, span.end);
        for (pane, on) in [
            (self.first.as_mut(), *side == Side::Request),
            (self.second.as_mut(), *side == Side::Response),
        ] {
            if let Some(p) = pane {
                let valid = p.wire().is_some_and(|w| span.end <= w.len()) && span.start < span.end;
                p.set_marks(if on && valid { vec![span] } else { Vec::new() });
            }
        }
    }

    /// The message shown, if it has loaded.
    pub fn pane(&self) -> Option<&Pane> {
        if self.response {
            self.second.as_ref()
        } else {
            self.first.as_ref()
        }
    }

    /// [`Self::pane`], mutably.
    pub fn pane_mut(&mut self) -> Option<&mut Pane> {
        if self.response {
            self.second.as_mut()
        } else {
            self.first.as_mut()
        }
    }

    /// True when it has two sides to switch between.
    pub fn two_sided(&self) -> bool {
        self.record.is_some()
            || self
                .callback
                .as_ref()
                .is_some_and(|c| c.interaction.kind == InteractionKind::Http)
    }

    /// The history row, once loaded.
    pub fn record(&self) -> Option<&HistoryRecord> {
        self.record.as_deref()
    }

    /// The callback, once loaded.
    pub fn callback(&self) -> Option<&StoredInteraction> {
        self.callback.as_ref()
    }

    /// The HTTP response while it is the side shown (the Render view).
    pub fn shown_response(&self) -> Option<&HttpMessage> {
        if !self.response {
            return None;
        }
        match (&self.record, &self.callback) {
            (Some(r), _) => r.response.as_ref(),
            (None, Some(c)) => c.interaction.http.as_ref()?.response.as_ref(),
            (None, None) => None,
        }
    }

    /// What the exchange verbs act on: the stored row, or an HTTP callback
    /// with the Oracle server that recorded it as its target (nothing
    /// reaches the original one).
    pub fn exchange(&self, oracle: &Oracle) -> Exchange {
        if let Some(r) = &self.record {
            let s = &r.summary;
            let (positions, mark) = match &self.subject {
                Subject::Exchange { side, span, .. } if span.start < span.end => (
                    (*side == Side::Request)
                        .then(|| span.clone())
                        .into_iter()
                        .collect(),
                    (span.end <= VIEW_CAP).then(|| (*side, span.clone())),
                ),
                _ => (Vec::new(), None),
            };
            return Exchange {
                history: Some(s.id),
                target: Some(Target::new(s.scheme, s.host.clone(), s.port)),
                request: Some(r.request.clone()),
                response: r.response.clone(),
                positions,
                mark,
            };
        }
        let Some(http) = self
            .callback
            .as_ref()
            .and_then(|c| c.interaction.http.as_ref())
        else {
            return Exchange::default();
        };
        Exchange {
            target: self
                .callback
                .as_ref()
                .and_then(|c| oracle.callback_target(&c.interaction, http.protocol)),
            request: Some(http.request.clone()),
            response: http.response.clone(),
            ..Exchange::default()
        }
    }
}
