//! Quick Cast's **Ask Apprentice…** (QC4, `docs/ux/quick-cast.md`): the
//! operator hands the built-in Apprentice the captured selection, a
//! reference to its request and its insertion context, in a new task
//! thread (design note §16.2, "Ask the Apprentice in a new task"); the
//! task's `propose_cast` call becomes a Cast card HEXE builds from the
//! validated Cast, and the card opens Quick Cast's configurator prefilled.
//!
//! Nothing here runs or saves a Cast: the configurator's own Run (scope
//! checked by Ritual) and Save are the only paths, on the operator's key.
//! The ask is an ordinary operator ask (it waits for the model slot, is
//! stopped like any answer, shows as a task in the Apprentice window); the
//! app only watches the snapshot for that task's Cast card or its end.
//! Everything is a cheap read of state the engine already sent: no I/O,
//! nothing blocks the UI thread.

use hexe_core::apprentice::driver::thread::ThreadId;
use hexe_core::apprentice::handoff::{HandoffKind, Payload};
use hexe_core::insertion::{Context, InsertionPoint};

use super::{AppState, Overlay};
use crate::action::Action;
use crate::apprentice::cards::{self, CAST_NO_SOURCE};
use crate::apprentice::ApprenticeCmd as Cmd;
use crate::engine::apprentice::{DriverState, ExchangeEnding, TaskError, ThreadState};
use crate::toast::ToastLevel;
use crate::tools::QuickCastSource;

/// Why the row is disabled: the Apprentice is not running.
pub const ASK_OFF: &str = "the Apprentice is off";
/// Why: no endpoint or model.
pub const ASK_UNCONFIGURED: &str = "no model endpoint is configured";
/// Why: HEXE will not talk to the endpoint.
pub const ASK_REFUSED: &str = "the model endpoint is refused";
/// Why: a remote endpoint not confirmed this session.
pub const ASK_CONSENT: &str = "confirm the remote endpoint first";
/// Why: tasks are off.
pub const ASK_NO_TASKS: &str = "tasks are off (max_tasks is 0)";
/// Why: the open-task cap is reached.
pub const ASK_FULL: &str = "task limit reached · close a task";
/// Why: one ask already waits.
pub const ASK_BUSY: &str = "an ask is already running";
/// Why: no engine yet.
pub const ASK_STARTING: &str = "the engine is still starting";

/// The ask in flight: which task thread answers it, and where it was made.
#[derive(Debug, Clone)]
pub struct CastAsk {
    /// The task thread (`task-3`).
    pub thread: ThreadId,
    /// The tool the operator asked from (the configurator opens by itself
    /// only while it is still shown and nothing covers it).
    pub tool: crate::tools::tab::TabId,
}

impl AppState {
    /// Why "Ask Apprentice…" cannot start now (`None`: it can). Read from
    /// the stored Apprentice snapshot; the short reasons are `AskError`'s
    /// and `TaskError`'s words.
    pub(crate) fn cast_ask_blocked(&self) -> Option<&'static str> {
        if self.engine.is_none() {
            return Some(ASK_STARTING);
        }
        if self.cast_ask.is_some() {
            return Some(ASK_BUSY);
        }
        let snap = &self.apprentice_snapshot;
        if !snap.running {
            return Some(ASK_OFF);
        }
        match snap.driver.state {
            DriverState::Unconfigured => return Some(ASK_UNCONFIGURED),
            DriverState::Refused(_) => return Some(ASK_REFUSED),
            DriverState::NeedsConsent => return Some(ASK_CONSENT),
            DriverState::Ready | DriverState::Answering { .. } | DriverState::Queued { .. } => {}
        }
        if snap.driver.max_tasks == 0 {
            return Some(ASK_NO_TASKS);
        }
        if snap.driver.open_tasks >= snap.driver.max_tasks {
            return Some(ASK_FULL);
        }
        None
    }

    /// The menu's `Ask Apprentice…` row when it cannot run (QC4 review
    /// U7): the short reason, and for the ones with a fix the row's text
    /// naming it with the live key (`off · Alt+Shift+A opens it`).
    pub(crate) fn cast_ask_row(&self) -> Option<crate::tools::quick_cast::AskBlocked> {
        let why = self.cast_ask_blocked()?;
        let chain = self.chain();
        let labels = self.labeler();
        let key = |a: &Action| labels.primary_full(a, &chain);
        let note = match why {
            ASK_OFF => key(&Action::Apprentice(Cmd::Start))
                .or_else(|| key(&Action::Apprentice(Cmd::Toggle)))
                .map(|k| format!("off · {k} opens it")),
            ASK_BUSY => key(&Action::QuickCastAskCancel).map(|k| format!("asking · {k} stops it")),
            _ => None,
        };
        Some(crate::tools::quick_cast::AskBlocked { why, note })
    }

    /// The whole reason for a refused ask, for the toast (the menu row's
    /// short one, made concrete).
    fn cast_ask_refusal(&self, short: &'static str) -> String {
        let snap = &self.apprentice_snapshot;
        let why = match (short, &snap.driver.state) {
            (ASK_REFUSED, DriverState::Refused(why)) => cards::safe(why, 160),
            // Short, so the fix survives an 80-column toast (QA-2421): the
            // row's own wording, with the palette when neither has a key.
            (ASK_OFF, _) => {
                let chain = self.chain();
                let labels = self.labeler();
                match labels
                    .primary_full(&Action::Apprentice(Cmd::Start), &chain)
                    .or_else(|| labels.primary_full(&Action::Apprentice(Cmd::Toggle), &chain))
                {
                    Some(k) => format!("Apprentice off · {k} opens it"),
                    None => "Apprentice off · palette › Start the Apprentice".to_owned(),
                }
            }
            (ASK_NO_TASKS, _) => "tasks are off · max_tasks is 0 in Settings › Apprentice".into(),
            (ASK_FULL, _) => format!(
                "task limit reached ({}) · close a task in the Apprentice window",
                snap.driver.max_tasks
            ),
            (ASK_BUSY, _) => {
                let key = self.key_hint(&Action::QuickCastAskCancel);
                format!("{ASK_BUSY} · {key} stops it")
            }
            _ => short.to_owned(),
        };
        format!("Ask Apprentice · {why}")
    }

    /// `Ask Apprentice…` (Enter on the row, or the palette): starts a task
    /// with HEXE's own prompt about the captured selection (else the
    /// focused one), the request's reference and the selection bytes.
    pub(crate) fn ask_apprentice_cast(&mut self) {
        let source = match self.quick_cast.take() {
            Some(s) => s,
            None => match self
                .active_tool()
                .map(|t| crate::tools::sources_of(t).quick_cast_source())
            {
                Some(Ok(mut s)) => {
                    s.base_row = self
                        .active_tool()
                        .and_then(|t| crate::tools::sources_of(t).insertion_base_row());
                    s
                }
                Some(Err(why)) => {
                    self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                    return;
                }
                None => {
                    let why = crate::tools::QUICK_CAST_NO_REQUEST;
                    self.toast(crate::tools::quick_cast_toast(why), ToastLevel::Info);
                    return;
                }
            },
        };
        self.refresh_apprentice();
        if let Some(short) = self.cast_ask_blocked() {
            let text = self.cast_ask_refusal(short);
            self.toast(text, ToastLevel::Info);
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let point = match InsertionPoint::from_selection(&source.message, source.span) {
            Ok(p) => p,
            Err(e) => {
                self.toast(
                    crate::tools::quick_cast_toast(&e.to_string()),
                    ToastLevel::Info,
                );
                return;
            }
        };
        let prompt = cast_prompt(&source, &point);
        let about: Vec<String> = source
            .base_row
            .map(|r| format!("request:{}", r.0))
            .into_iter()
            .collect();
        let selection = source
            .span
            .get(source.message.as_bytes())
            .filter(|b| !b.is_empty())
            .map(<[u8]>::to_vec);
        let title = format!("Cast for {}", point.context.taxonomy());
        let api = engine.apprentice();
        match api.new_task_with(&title, prompt, about, selection) {
            Ok(id) => {
                // The window shows the task: its Esc / Stop stops this ask.
                api.show_thread(&id);
                self.cast_sources.retain(|(t, _)| *t != id.to_string());
                self.cast_sources.push((id.to_string(), source));
                let over = self
                    .cast_sources
                    .len()
                    .saturating_sub(crate::apprentice::CAST_SOURCES);
                self.cast_sources.drain(..over);
                self.cast_ask = Some(CastAsk {
                    thread: id,
                    tool: self.active,
                });
                // How to stop it (QC4 review U6); the status chip says
                // `asking for a Cast` beside it, and the window it opens
                // shows the task.
                let text = self.cast_ask_stop_toast();
                self.toast(text, ToastLevel::Info);
                self.refresh_apprentice();
            }
            Err(TaskError::Full { max: 0, .. }) => {
                let text = self.cast_ask_refusal(ASK_NO_TASKS);
                self.toast(text, ToastLevel::Warn);
            }
            Err(TaskError::Full { .. }) => {
                let text = self.cast_ask_refusal(ASK_FULL);
                self.toast(text, ToastLevel::Warn);
            }
            Err(e) => self.toast(
                format!("Ask Apprentice · {}", cards::safe(&e.to_string(), 160)),
                ToastLevel::Warn,
            ),
        }
    }

    /// The toast once an ask is sent: `Drafting a Cast · <key> stops it`
    /// with `cast.ask_cancel`'s live key, else where the palette has it
    /// (`Stop: ^P › Cancel Cast ask`, the palette's live key; unbound by
    /// default). Short enough to sit whole beside the status chip at 80
    /// columns.
    fn cast_ask_stop_toast(&self) -> String {
        let action = Action::QuickCastAskCancel;
        let (labels, chain) = (self.labeler(), self.chain());
        match labels.primary_full(&action, &chain) {
            Some(key) => format!("Drafting a Cast · {key} stops it"),
            None => {
                let title = action.title();
                let name = title.split(" (").next().unwrap_or(title);
                let palette = labels
                    .primary_compact(&Action::CommandPalette, &chain)
                    .unwrap_or_else(|| "palette".to_owned());
                format!("Stop: {palette} › {name}")
            }
        }
    }

    /// `cast.ask_cancel`: stops the ask's task answer; no Cast comes.
    pub(crate) fn cancel_cast_ask(&mut self) {
        let Some(ask) = self.cast_ask.take() else {
            self.toast("No Apprentice ask is running", ToastLevel::Info);
            return;
        };
        if let Some(engine) = &self.engine {
            engine.apprentice().stop_thread(&ask.thread);
        }
        self.toast("Stopped asking the Apprentice · no Cast", ToastLevel::Info);
        self.refresh_apprentice();
    }

    /// The ask in flight, if any (the status chip says so).
    pub(crate) fn cast_asking(&self) -> bool {
        self.cast_ask.is_some()
    }

    /// Refreshes what the Cast cards need outside the render path: which
    /// asks' requests are kept, and whether the focused pane has a request
    /// a card without one could open on.
    pub(super) fn cast_card_focus(&mut self) {
        let ok = self
            .active_tool()
            .map(|t| crate::tools::sources_of(t).quick_cast_source())
            .is_some_and(|r| r.is_ok());
        self.apprentice.cast_focus = (!ok).then_some(CAST_NO_SOURCE);
        self.apprentice.cast_threads = self.cast_sources.iter().map(|(t, _)| t.clone()).collect();
    }

    /// A new snapshot while an ask waits: its task's Cast card opens the
    /// configurator (only on the surface the operator asked from with
    /// nothing above it; otherwise a toast and the card waits in the
    /// window), or its end without one says why.
    pub(super) fn cast_ask_progress(&mut self) {
        let Some(ask) = self.cast_ask.clone() else {
            return;
        };
        let thread = ask.thread.to_string();
        let snap = &self.apprentice_snapshot;
        let card = snap
            .handoffs
            .iter()
            .rev()
            .find(|h| {
                h.kind() == HandoffKind::Cast
                    && h.asked
                        .as_ref()
                        .and_then(|a| a.thread.as_ref())
                        .is_some_and(|t| t.id == thread)
            })
            .map(|h| h.id);
        if let Some(id) = card {
            self.cast_ask = None;
            let here = self.overlay.is_none() && self.scry.is_none() && self.active == ask.tool;
            if !(here && self.open_proposed_cast(id)) {
                let key = self.key_hint(&Action::Apprentice(Cmd::Toggle));
                self.toast(
                    format!("Apprentice proposed a Cast · {key} reviews it"),
                    ToastLevel::Info,
                );
            }
            return;
        }
        let ended = match snap.threads.iter().find(|t| t.id == ask.thread) {
            None => Some("the task is gone".to_owned()),
            Some(t) if matches!(t.state, ThreadState::Answering | ThreadState::Queued) => None,
            Some(t) => match &t.ending {
                None => None,
                Some(ExchangeEnding::Done) => Some(String::new()),
                Some(ExchangeEnding::Stopped(line)) => Some(cards::safe(line, 160)),
                Some(ExchangeEnding::Halted(_)) => Some("the Apprentice was halted".into()),
                Some(ExchangeEnding::Closed) => Some("the project closed".into()),
            },
        };
        if let Some(why) = ended {
            self.cast_ask = None;
            let text = if why.is_empty() {
                "Apprentice proposed no Cast".to_owned()
            } else {
                format!("Apprentice proposed no Cast · {why}")
            };
            self.toast(
                crate::tools::proxy::columns::fit(&text, 100),
                ToastLevel::Info,
            );
        }
    }

    /// Opens Cast card `id` in the configurator, prefilled: on the request
    /// its ask was about when the app still holds it, else on the focused
    /// request. The Cast is read back from the card's TOML through the core
    /// validator (a hand-edited handoff file cannot smuggle a path in).
    /// Returns whether the form opened.
    pub(crate) fn open_proposed_cast(&mut self, id: u64) -> bool {
        let Some(handoff) = self
            .apprentice_snapshot
            .handoffs
            .iter()
            .find(|h| h.id == id)
            .cloned()
        else {
            return false;
        };
        let Payload::Cast(card) = &handoff.payload else {
            return false;
        };
        let cast = match hexe_core::cast::Cast::from_toml(card.toml.as_bytes()) {
            Ok(c) => c,
            Err(e) => {
                self.toast(
                    format!(
                        "This Cast does not read · {}",
                        cards::safe(&e.to_string(), 120)
                    ),
                    ToastLevel::Warn,
                );
                return false;
            }
        };
        let thread = handoff
            .asked
            .as_ref()
            .and_then(|a| a.thread.as_ref())
            .map(|t| t.id.clone());
        let kept = thread.and_then(|t| {
            self.cast_sources
                .iter()
                .find(|(k, _)| *k == t)
                .map(|(_, s)| s.clone())
        });
        let source = kept.or_else(|| {
            self.active_tool()
                .and_then(|t| crate::tools::sources_of(t).quick_cast_source().ok())
                .map(|mut s: QuickCastSource| {
                    s.base_row = self
                        .active_tool()
                        .and_then(|t| crate::tools::sources_of(t).insertion_base_row());
                    s
                })
        });
        let Some(source) = source else {
            self.toast(CAST_NO_SOURCE, ToastLevel::Info);
            return false;
        };
        // Leaving the window follows its Esc rule (as Open in Transmuter).
        if matches!(self.overlay, Some(Overlay::Apprentice(_))) {
            self.apprentice_hide();
        }
        let dir = self.casts_dir_label();
        let form = crate::tools::quick_cast_form::CastForm::from_cast(
            &cast,
            source,
            self.home_dir.clone(),
            dir,
        );
        self.overlay = Some(Overlay::CastForm(Box::new(form)));
        if let Some(engine) = &self.engine {
            engine.apprentice().mark_cast_opened(id);
        }
        self.dirty = true;
        true
    }
}

/// HEXE's fixed prompt for the ask: what was selected, its classified
/// context and encoding, the host, and to call `propose_cast` once. The
/// selection bytes travel in the driver's own capped selection field, the
/// request as its `about` reference; nothing else of the request.
pub fn cast_prompt(source: &QuickCastSource, point: &InsertionPoint) -> String {
    let host = crate::tools::quick_cast::host_label(&source.target);
    let what = if source.span.is_empty() {
        "a caret position (nothing selected)".to_owned()
    } else {
        let n = source.span.len();
        format!("{n} byte{} (the selection)", if n == 1 { "" } else { "s" })
    };
    let context = if point.context == Context::Custom {
        "a spot the classifier could not name (custom)".to_owned()
    } else {
        point.context.taxonomy()
    };
    let request = match source.base_row {
        Some(r) => format!(
            " The request is request:{}; list_insertion_points and get_entity read it.",
            r.0
        ),
        None => " The request is not in history: only the selection and this context are known."
            .to_owned(),
    };
    format!(
        "Quick Cast: I selected {what} in a request to {host} and want a Cast to fuzz that spot. \
         Insertion context: {context}; its encoding: {}.{request} \
         Call propose_cast exactly once with a Cast suited to this point: single characters, \
         short markers or small ranges, no file payloads, encoding \"context\" unless the bytes \
         must go out unencoded, and a one-sentence rationale. I review and edit it before \
         anything is sent.",
        point.encoding.label()
    )
}
