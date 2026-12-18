//! The filter line's note (playtest E9 §5, §6): one row at the top of a
//! history list, under the context line that holds the filter. It says
//! why a typed filter cannot be used (the list keeps the last good result
//! meanwhile), offers the field names a half-typed word can complete to,
//! or passes on a hint (`stat:` is searched as text). Shared by Traffic ›
//! proxy and Traffic › all; pure (state in, cells and hit targets out).

use hexe_core::history::filter_lang::{self as lang, Field, FieldInfo};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::HistoryAction;
use super::columns;
use super::filter::{HistoryFilter, LineInput};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;

/// What the note row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Note {
    /// The typed filter has an error: the text it marks and why.
    Error {
        /// The marked part of the filter (`end` for a missing value).
        at: String,
        /// One line.
        message: String,
    },
    /// The word at the caret can complete to these fields.
    Complete(Vec<FieldInfo>),
    /// A hint about a filter that works.
    Hint(String),
}

/// The note for `filter`, with `input` the open filter field (if any).
pub(crate) fn note(filter: &HistoryFilter, input: Option<&LineInput>) -> Option<Note> {
    if let Some(e) = filter.error() {
        // A field name just typed (`method:` at the caret) is a value still
        // to come, not a mistake yet: say what it takes, unmarked.
        if let Some(info) = input.and_then(awaiting_value) {
            return Some(Note::Hint(format!(
                "{}: {} · e.g. {}",
                info.name, info.kind, info.example
            )));
        }
        let at = filter
            .text
            .get(e.span.start..e.span.end)
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| "end".to_owned(), columns::clean);
        return Some(Note::Error {
            at,
            message: e.message,
        });
    }
    if let Some((_, fields)) = input.and_then(completion) {
        return Some(Note::Complete(fields));
    }
    filter
        .hints()
        .into_iter()
        .next()
        .map(|h| Note::Hint(h.message))
}

/// The field whose name (and colon) ends the open field at its caret:
/// `method:` typed or completed, its value not begun.
fn awaiting_value(input: &LineInput) -> Option<FieldInfo> {
    let text = input.text();
    let caret = text
        .char_indices()
        .nth(input.caret())
        .map_or(text.len(), |(i, _)| i);
    if caret != text.len() {
        return None;
    }
    let word = text
        .strip_suffix(':')?
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '-' | '('))
        .next()?;
    Field::from_name(word).map(|f| f.info())
}

/// The half-typed field name at the caret of `input`: its start (in
/// chars, after any `-` or `(`) and the fields it can complete to. `None`
/// when the caret is not at the end of such a word.
pub(crate) fn completion(input: &LineInput) -> Option<(usize, Vec<FieldInfo>)> {
    let chars: Vec<char> = input.text().chars().collect();
    let caret = input.caret().min(chars.len());
    if chars
        .get(caret)
        .is_some_and(|c| !c.is_whitespace() && *c != ')')
    {
        return None;
    }
    let start = chars
        .get(..caret)?
        .iter()
        .rposition(|c| c.is_whitespace() || matches!(c, '-' | '('))
        .map_or(0, |i| i + 1);
    let word: String = chars.get(start..caret)?.iter().collect();
    let fields = lang::complete_field(&word);
    (!fields.is_empty()).then_some((start, fields))
}

/// Completes the half-typed field name at the caret with `field` (the
/// first candidate when `None`). True if the text changed.
pub(crate) fn complete(input: &mut LineInput, field: Option<Field>) -> bool {
    let Some((start, fields)) = completion(input) else {
        return false;
    };
    let pick = match field {
        Some(f) => fields.iter().find(|i| i.field == f),
        None => fields.first(),
    };
    let Some(pick) = pick else { return false };
    let caret = input.caret();
    let chars: Vec<char> = input.text().chars().collect();
    let before: String = chars.iter().take(start).collect();
    let after: String = chars.iter().skip(caret).collect();
    let typed = format!("{before}{}:", pick.name);
    let caret_at = typed.chars().count();
    *input = LineInput::with_text(&format!("{typed}{after}"));
    input.set_caret(caret_at);
    true
}

/// The action a suggestion's click fires.
fn complete_action(field: Field) -> Action {
    let n = Field::ALL.iter().position(|f| *f == field).unwrap_or(0);
    Action::History(HistoryAction::CompleteWith(u8::try_from(n).unwrap_or(0)))
}

/// The field a [`HistoryAction::CompleteWith`] names.
pub(crate) fn field_of(n: u8) -> Option<Field> {
    Field::ALL.get(usize::from(n)).copied()
}

/// Draws `note` in the top row of `area` and returns the rest. A click on
/// an error opens the filter (`search`); a click on a field completes it.
/// `complete_key`: the key that completes (the field's Tab), if bound.
pub(crate) fn draw(
    note: &Note,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
    complete_key: Option<&str>,
) -> Rect {
    if area.height < 2 || area.width < 4 {
        return area;
    }
    let row = Rect { height: 1, ..area };
    let rest = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let mut spans: Vec<Span> = vec![Span::raw(" ")];
    match note {
        Note::Error { at, message } => {
            let mark = Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD);
            spans.push(Span::styled("✗ ", mark));
            spans.push(Span::styled(
                columns::fit(at, 24),
                mark.add_modifier(Modifier::UNDERLINED),
            ));
            spans.push(Span::styled(format!("  {message}"), theme.muted()));
            hits.push(row, HitTarget::Button(Box::new(Action::Search)));
        }
        Note::Hint(text) => {
            spans.push(Span::styled(columns::clean(text), theme.muted()));
        }
        Note::Complete(fields) => {
            let lead = match complete_key {
                Some(k) => format!("{k} completes "),
                None => "fields ".to_owned(),
            };
            spans.push(Span::styled(lead.clone(), theme.muted()));
            let mut x = row.x + 1 + u16::try_from(lead.chars().count()).unwrap_or(0);
            for (i, f) in fields.iter().enumerate() {
                let label = format!("{}:", f.name);
                let w = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
                if x.saturating_add(w) > row.right() {
                    break;
                }
                let style = if i == 0 {
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.key)
                };
                spans.push(Span::styled(label, style));
                hits.push(
                    Rect { x, width: w, ..row },
                    HitTarget::Button(Box::new(complete_action(f.field))),
                );
                spans.push(Span::raw("  "));
                x = x.saturating_add(w + 2);
            }
            if let [one] = fields.as_slice() {
                spans.push(Span::styled(
                    format!("{} · e.g. {}", one.kind, one.example),
                    theme.muted(),
                ));
            }
        }
    }
    let line = Line::from(spans);
    frame.render_widget(Paragraph::new(line).style(theme.base()), row);
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> LineInput {
        LineInput::with_text(text)
    }

    #[test]
    fn a_half_typed_field_name_completes() {
        let mut i = at_end("login sta");
        let (start, fields) = completion(&i).expect("candidates");
        assert_eq!(start, 6);
        let names: Vec<&str> = fields.iter().map(|f| f.name).collect();
        assert_eq!(names, ["status", "static"]);
        assert!(complete(&mut i, None));
        assert_eq!(i.text(), "login status:");
        let mut i = at_end("-sta");
        assert!(complete(&mut i, Some(Field::Static)));
        assert_eq!(i.text(), "-static:");
        // Nothing to complete: a whole name, a value, plain words.
        for t in ["host", "host:a", "", "login ", "xyz"] {
            assert!(completion(&at_end(t)).is_none(), "{t:?}");
        }
        // The caret inside a word completes nothing; before a space it does.
        let mut i = at_end("ho x");
        i.set_caret(2);
        assert_eq!(completion(&i).map(|(s, _)| s), Some(0));
        assert!(complete(&mut i, None));
        assert_eq!((i.text(), i.caret()), ("host: x", 5));
        i.set_caret(1);
        assert!(completion(&i).is_none());
    }

    #[test]
    fn the_note_says_error_completion_or_hint() {
        let mut f = HistoryFilter::default();
        f.set_text("status:4x9");
        assert_eq!(
            note(&f, None),
            Some(Note::Error {
                at: "4x9".into(),
                message: "status: expected 404, 4xx, 400..499 or >=500".into()
            })
        );
        f.set_text("host:");
        assert!(matches!(note(&f, None), Some(Note::Error { at, .. }) if at == "host:"));
        // Just typed or completed in the open field: what it takes, no mark.
        assert_eq!(
            note(&f, Some(&at_end("host:"))),
            Some(Note::Hint(
                "host: host or *.glob · e.g. host:*.example.com".into()
            ))
        );
        f.set_text("x -method:");
        assert!(matches!(
            note(&f, Some(&at_end("x -method:"))),
            Some(Note::Hint(_))
        ));
        let mut i = at_end("host: x");
        i.set_caret(5);
        f.set_text("host: x");
        assert!(
            matches!(note(&f, Some(&i)), Some(Note::Error { .. })),
            "not at the end"
        );
        f.set_text("la");
        assert_eq!(note(&f, None), None, "closed: no completion");
        assert!(matches!(note(&f, Some(&at_end("la"))), Some(Note::Complete(v)) if v.len() == 1));
        f.set_text("stat:4xx");
        assert!(matches!(note(&f, None), Some(Note::Hint(h)) if h.contains("status:")));
    }
}
