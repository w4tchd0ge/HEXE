//! Selection verbs (P0.1): one registry of "do X to this span" actions and
//! one description of what the focused surface offers them.
//!
//! A surface that shows a message (a request or response editor, a Render
//! view) exposes a [`Subject`]: the selected bytes, or the whole message
//! when nothing is selected, with the span and the message they sit in. A
//! [`Verb`] says which [`Action`] runs it, whether it is offered on a
//! subject and why it cannot run ([`Verb::check`], the menu row's disabled
//! reason). The shared editor menu ([`crate::menu::editor_entries`]), the
//! Space menu's Act group and the app's action fallback all read
//! [`Verb::ALL`], so:
//!
//! - a new surface gets every verb by exposing its editor
//!   ([`crate::tools::ToolView::focused_editor`]) or Render source;
//! - a new verb is one variant here plus its `run` arm in `verbs/app.rs`,
//!   and it appears on every surface.
//!
//! This module is pure (no app state, no I/O); running a verb lives in the
//! app-side child module.

use std::borrow::Cow;

use hexe_core::http::{HttpMessage, MessageKind, Span};

use crate::action::Action;
use crate::editor::Editor;
use crate::menu::{Entry, Item, NO_SELECTION};

/// Which kind of content a [`Subject`] is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// A request's raw bytes (an editor).
    Request,
    /// A response's raw bytes (an editor).
    Response,
    /// Text as shown, not raw message bytes (a Render view).
    Shown,
}

/// What the focused surface offers a verb: the selection, or the whole
/// message when nothing is selected.
#[derive(Debug, Clone)]
pub struct Subject<'a> {
    /// Where the bytes are from.
    pub side: Side,
    /// The selected bytes, else the whole message.
    pub bytes: Cow<'a, [u8]>,
    /// The selection's span in [`Subject::message`]; `None` when the bytes
    /// are the whole message, or are not raw message bytes.
    pub span: Option<Span>,
    /// The message the bytes sit in (raw bytes authoritative, rule 2);
    /// `None` for [`Side::Shown`].
    pub message: Option<Cow<'a, HttpMessage>>,
    /// The surface can be edited: a verb may put its result in place of
    /// the selection.
    pub editable: bool,
}

impl<'a> Subject<'a> {
    /// The subject a message editor offers: its selection, else its message.
    pub fn of_editor(ed: &'a Editor) -> Self {
        let msg = ed.message();
        let span = ed.selection();
        let bytes = match span {
            Some(_) => ed.selected_bytes(),
            None => msg.as_bytes(),
        };
        Self {
            side: match msg.kind() {
                MessageKind::Request => Side::Request,
                MessageKind::Response => Side::Response,
            },
            bytes: Cow::Borrowed(bytes),
            span,
            message: Some(Cow::Borrowed(msg)),
            // QA-TX9-T3: a hex-view body is not editable either.
            editable: ed.insert_refusal().is_none(),
        }
    }

    /// The subject a Render view offers: its selected text as shown, else
    /// the response.
    pub fn of_shown(bytes: Vec<u8>) -> Subject<'static> {
        Subject {
            side: Side::Shown,
            bytes: Cow::Owned(bytes),
            span: None,
            message: None,
            editable: false,
        }
    }

    /// True when the bytes are a selection inside a raw message.
    pub fn selected(&self) -> bool {
        self.span.is_some()
    }

    /// A copy that borrows nothing, to run a verb with while the app
    /// changes (a message clone shares its buffer).
    pub fn into_owned(self) -> Subject<'static> {
        Subject {
            side: self.side,
            bytes: Cow::Owned(self.bytes.into_owned()),
            span: self.span,
            message: self.message.map(|m| Cow::Owned(m.into_owned())),
            editable: self.editable,
        }
    }
}

/// A selection verb. Add a variant, list it in [`Verb::ALL`], give it an
/// action and a `run` arm (`verbs/app.rs`): every surface then offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verb {
    /// Send the bytes to Transmuter (G2).
    Transmute,
    /// Pipe the bytes to a shell command's stdin (P0.4).
    Pipe,
    /// Transmute the bytes with a saved recipe, previewed before anything
    /// is replaced or copied (TX-T9, `transmuter.recipe.on_selection`).
    Recipe,
    /// Keep the selected text as a project variable (P0.2).
    SetVar,
    /// Quick Cast: fire a saved Cast (or a matching check) at the selected
    /// span of a request, or at its caret (QC1/QC2).
    QuickCast,
}

/// A reason a verb cannot run: only requests can be scanned.
pub const REQUEST_ONLY: &str = "requests only";
/// A reason a verb cannot run: there are no bytes.
pub const EMPTY: &str = "empty";

impl Verb {
    /// Every verb, in menu order.
    pub const ALL: [Verb; 5] = [
        Verb::Transmute,
        Verb::Pipe,
        Verb::Recipe,
        Verb::QuickCast,
        Verb::SetVar,
    ];

    /// The action that runs the verb (its key, palette row and menu row).
    pub fn action(self) -> Action {
        match self {
            Verb::Transmute => Action::SendToTransmuter,
            Verb::Pipe => Action::PipeToShell,
            Verb::Recipe => Action::Transmuter(crate::action::TransmuterCmd::Recipe(
                crate::tools::transmuter::recipe::cmd::RecipeCmd::OnSelection,
            )),
            Verb::SetVar => Action::SetVarFromSelection,
            Verb::QuickCast => Action::QuickCast,
        }
    }

    /// The verb `action` runs, if it is one.
    pub fn for_action(action: &Action) -> Option<Verb> {
        Self::ALL.into_iter().find(|v| v.action() == *action)
    }

    /// The menu row's label when it is not the action's title.
    fn label(self) -> Option<&'static str> {
        match self {
            Verb::Transmute => None,
            Verb::Pipe => Some("Pipe to shell…"),
            Verb::Recipe => Some("Transmute with recipe…"),
            Verb::SetVar => Some("Set variable…"),
            Verb::QuickCast => Some("Quick Cast…"),
        }
    }

    /// True when a surface offering `s` lists the verb at all (a verb that
    /// can never apply there is left out instead of shown disabled, so menus
    /// stay short).
    pub fn offered(self, s: &Subject) -> bool {
        match self {
            Verb::Transmute | Verb::Pipe | Verb::Recipe | Verb::SetVar => true,
            Verb::QuickCast => s.side == Side::Request,
        }
    }

    /// Why the verb cannot run on `s` (a menu row's reason), or `Ok`.
    pub fn check(self, s: &Subject) -> Result<(), &'static str> {
        match self {
            Verb::Transmute | Verb::Pipe | Verb::Recipe if s.bytes.is_empty() => Err(EMPTY),
            Verb::Transmute | Verb::Pipe | Verb::Recipe => Ok(()),
            Verb::QuickCast if s.side != Side::Request => Err(REQUEST_ONLY),
            // No selection is the caret: an `insert` Cast fires there (a
            // `wrap` Cast's row says it needs bytes).
            Verb::QuickCast => Ok(()),
            Verb::SetVar if s.side == Side::Shown || !s.selected() => Err(NO_SELECTION),
            Verb::SetVar => Ok(()),
        }
    }
}

/// The label of the submenu holding the verbs that are not top-level rows.
pub const SUBMENU: &str = "Selection";

impl Verb {
    /// True for a verb drawn as a row of the menu itself; the others share
    /// the [`SUBMENU`] row, so a menu grows by one row however many verbs
    /// are added.
    fn top_level(self) -> bool {
        matches!(self, Verb::Transmute | Verb::QuickCast)
    }

    /// The verb's menu row for `s`, disabled with its reason.
    fn row(self, s: &Subject) -> Entry {
        let mut item = Item::new(self.action());
        if let Some(label) = self.label() {
            item = item.label(label);
        }
        let reason = self.check(s).err();
        item.enabled_if(reason.is_none(), reason.unwrap_or_default())
            .into()
    }
}

/// The verb rows for a surface offering `s`, each disabled with its reason:
/// the top-level verbs, then one [`SUBMENU`] row for the rest.
pub fn entries(s: &Subject) -> Vec<Entry> {
    let offered = || Verb::ALL.into_iter().filter(|v| v.offered(s));
    let mut out: Vec<Entry> = offered()
        .filter(|v| v.top_level())
        .map(|v| v.row(s))
        .collect();
    let rest: Vec<Entry> = offered()
        .filter(|v| !v.top_level())
        .map(|v| v.row(s))
        .collect();
    if !rest.is_empty() {
        out.push(crate::menu::Submenu::new(SUBMENU, rest).into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(raw: &'static [u8]) -> Editor {
        Editor::new(HttpMessage::detect(raw))
    }

    fn row<'m>(entries: &'m [Entry], action: &Action) -> Option<&'m Item> {
        entries.iter().find_map(|e| match e {
            Entry::Item(i) if i.action == *action => Some(i),
            _ => None,
        })
    }

    #[test]
    fn an_editor_without_a_selection_offers_its_whole_message() {
        let ed = editor(b"GET /?q=1 HTTP/1.1\r\nHost: a\r\n\r\n");
        let s = Subject::of_editor(&ed);
        assert_eq!(s.side, Side::Request);
        assert_eq!(&*s.bytes, ed.message().as_bytes());
        assert!(!s.selected());
        assert_eq!(Verb::Transmute.check(&s), Ok(()));
        // The caret: Quick Cast inserts there (QC1).
        assert_eq!(Verb::QuickCast.check(&s), Ok(()));
    }

    #[test]
    fn a_request_selection_takes_every_verb() {
        let mut ed = editor(b"GET /?q=1 HTTP/1.1\r\nHost: a\r\n\r\n");
        ed.set_selection(Span::new(8, 9));
        let s = Subject::of_editor(&ed);
        assert_eq!(&*s.bytes, b"1");
        assert_eq!(s.span, Some(Span::new(8, 9)));
        for v in Verb::ALL {
            assert!(v.offered(&s), "{v:?}");
            assert_eq!(v.check(&s), Ok(()), "{v:?}");
        }
        let rows = entries(&s);
        // The top-level verbs and the one submenu row for the rest
        // (Pipe to shell…, Transmute with recipe…, Set variable…).
        assert_eq!(rows.len(), 3);
        match rows.last() {
            Some(Entry::Submenu(m)) if m.label == SUBMENU => {
                let actions: Vec<_> = m
                    .entries
                    .iter()
                    .filter_map(|e| match e {
                        Entry::Item(i) => Some(i.action.clone()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    actions,
                    [
                        Action::PipeToShell,
                        Verb::Recipe.action(),
                        Action::SetVarFromSelection
                    ]
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(
            row(&rows, &Action::PipeToShell).is_none(),
            "Pipe is in the submenu"
        );
        assert!(row(&rows, &Action::QuickCast).is_some_and(|i| i.disabled.is_none()));
    }

    #[test]
    fn a_response_is_not_offered_quick_cast() {
        let mut ed = editor(b"HTTP/1.1 200 OK\r\n\r\nhello");
        ed.set_selection(Span::new(19, 24));
        let s = Subject::of_editor(&ed);
        assert_eq!(s.side, Side::Response);
        assert!(!Verb::QuickCast.offered(&s));
        assert_eq!(Verb::QuickCast.check(&s), Err(REQUEST_ONLY));
        let rows = entries(&s);
        assert!(row(&rows, &Action::QuickCast).is_none());
        assert!(row(&rows, &Action::SendToTransmuter).is_some());
    }

    #[test]
    fn an_empty_message_disables_transmute_with_its_reason() {
        let ed = editor(b"");
        let rows = entries(&Subject::of_editor(&ed));
        assert_eq!(
            row(&rows, &Action::SendToTransmuter).and_then(|i| i.disabled),
            Some(EMPTY)
        );
    }

    #[test]
    fn every_verb_has_its_own_action() {
        for v in Verb::ALL {
            assert_eq!(Verb::for_action(&v.action()), Some(v));
        }
        assert_eq!(Verb::for_action(&Action::Copy), None);
    }

    #[test]
    fn an_owned_subject_keeps_the_span_and_bytes() {
        let mut ed = editor(b"GET /?q=1 HTTP/1.1\r\n\r\n");
        ed.set_selection(Span::new(8, 9));
        let s = Subject::of_editor(&ed).into_owned();
        assert_eq!(&*s.bytes, b"1");
        assert_eq!(s.span, Some(Span::new(8, 9)));
        assert!(s.message.is_some());
    }
}

#[cfg(test)]
#[path = "verbs/tests.rs"]
mod app_tests;

#[cfg(test)]
#[path = "verbs/qa_tests.rs"]
mod qa_tests;
