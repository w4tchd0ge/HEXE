//! The Oracle server's state as a crumb of the context line (`oracle.md`
//! §12.1, QA-2758): the server, its health, the insecure markers and the
//! Poll / Retry / Start button, in every width.

use std::time::SystemTime;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::text::{self, cells, clean, fit, fit_left};
use super::Oracle;
use crate::action::Action;
use crate::engine::OastHealth;
use crate::shell::context_line::{ContextLine, Crumb};
use crate::tools::RenderCx;

fn bold(style: Style) -> Style {
    style.add_modifier(Modifier::BOLD)
}

/// Adds the server's state to `line`, its click running the button's
/// action. Nothing while Oracle is off.
pub(crate) fn status_crumb(t: &Oracle, cx: &RenderCx, line: &mut ContextLine<'_>) {
    // QA-2758: the header's widest form, with its narrower ones for the
    // line to fall back on before the crumb drops (the server, its health,
    // the insecure markers and the Poll / Retry / Start button, §12.1).
    let text_of =
        |spans: &[Span<'static>]| spans.iter().map(|s| s.content.as_ref()).collect::<String>();
    let mut forms = status_forms(t, cx).into_iter();
    if let Some((spans, button, marked)) = forms.next() {
        let text = text_of(&spans).trim().to_owned();
        if !text.is_empty() {
            // The insecure markers are the only lasting reminder (§12.1):
            // on the context line no form drops them (the view tab goes
            // first, then the whole crumb).
            let mut shorter: Vec<String> = Vec::new();
            for (spans, _, has_markers) in forms {
                let s = text_of(&spans).trim().to_owned();
                if marked && !has_markers {
                    continue;
                }
                if s != text && !s.is_empty() && !shorter.contains(&s) {
                    shorter.push(s);
                }
            }
            line.crumbs.push(Crumb {
                text,
                action: button.map(|(_, a)| a),
            });
            line.crumb_forms = shorter;
            line.crumb_first = matches!(
                t.health,
                OastHealth::Stopped {
                    new_client: false,
                    ..
                }
            );
        }
    }
}

/// How much of a header part a narrowing level keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// The long form.
    Full,
    /// The short form (cut server, `[ Poll ]`, `! http`).
    Short,
    /// Markers only: both in one word (`! insecure`).
    Tiny,
    /// The short markers without the space after `!` (`!http !no cert`;
    /// ST0 U4: they give that room before the server or the button go).
    Tight,
    /// [`Keep::Tiny`] tightened (`!insecure`).
    TinyTight,
    /// Dropped.
    Gone,
}

/// A header button: long and short label, its action, whether it is live.
type HeaderButton = (&'static str, &'static str, Action, bool);

/// The state word, its style, the time shown and the button.
type StatusParts = (String, Style, Option<SystemTime>, Option<HeaderButton>);

/// The server status in each of its forms, widest first ([`status_line`]
/// draws the first that fits; the lens context line falls back through
/// them, QA-2758). Empty while Oracle is off.
fn status_forms(t: &Oracle, cx: &RenderCx) -> Vec<StatusForm> {
    // QA-3011: a stop reason that names the server (`◇ <id> is not loaded`)
    // says it for both, and has the server's room; the short reason stays
    // the fallback where that is too wide.
    if let OastHealth::Stopped {
        reason,
        new_client: false,
    } = &t.health
    {
        let server = t.setup.server.as_str();
        if !server.is_empty() && clean(reason).contains(server) {
            let mut forms = forms_of(t, cx, "", REASON_CELLS + cells(server) + 1);
            forms.extend(forms_of(t, cx, "", REASON_CELLS));
            return forms;
        }
    }
    forms_of(t, cx, &t.setup.server, REASON_CELLS)
}

/// Cells a stop reason gets beside the server's name.
const REASON_CELLS: usize = 30;

/// [`status_forms`] with `server` as the name shown (empty: none) and a stop
/// reason cut to `reason_cells`.
fn forms_of(t: &Oracle, cx: &RenderCx, server: &str, reason_cells: usize) -> Vec<StatusForm> {
    let theme = cx.theme;
    let muted = theme.muted();
    let (word, word_style, time, button): StatusParts = match &t.health {
        OastHealth::Off => return Vec::new(),
        OastHealth::Starting => ("… connecting".to_owned(), muted, None, None),
        OastHealth::Ok if t.polling => (
            "✓ polling…".to_owned(),
            Style::default().fg(theme.ok),
            None,
            Some(("[ Poll now ]", "[ Poll ]", Action::OastPollNow, false)),
        ),
        OastHealth::Ok => (
            "✓".to_owned(),
            Style::default().fg(theme.ok),
            t.last_ok,
            Some(("[ Poll now ]", "[ Poll ]", Action::OastPollNow, true)),
        ),
        OastHealth::Unreachable { since, .. } => (
            "✗ unreachable".to_owned(),
            Style::default().fg(theme.warn),
            Some(*since),
            Some((
                "[ Retry now ]",
                "[ Retry ]",
                Action::OastPollNow,
                !t.polling,
            )),
        ),
        OastHealth::Stopped {
            new_client: true, ..
        } => (
            "✗ stopped".to_owned(),
            Style::default().fg(theme.danger),
            None,
            Some((
                "[ Start new client ]",
                "[ New client ]",
                Action::OastNewClient,
                true,
            )),
        ),
        OastHealth::Stopped { reason, .. } => (
            format!("✗ stopped · {}", fit(&clean(reason), reason_cells)),
            Style::default().fg(theme.danger),
            None,
            None,
        ),
    };
    let unreachable = matches!(t.health, OastHealth::Unreachable { .. });
    // (long, short): the short forms keep the warning on narrow terminals
    // after the server name is gone (QA-30).
    let mut markers: Vec<(&str, &str)> = Vec::new();
    if t.setup.plain_http {
        markers.push(("! plain http", "! http"));
    }
    if t.setup.no_cert_check {
        markers.push(("! no cert check", "! no cert"));
    }
    // (utc, time, button, server, markers), widest first. The state glyph
    // and word are never dropped; the markers outlast the server name and
    // the button, as they are the only lasting reminder (§12.1).
    // ST0 (U4): the markers tighten before the server name goes, and the
    // short button (`[ Retry ]`) outlasts the server name; both markers
    // named still outrank the button (`!insecure [ Retry ]` only where
    // `!http !no cert` does not fit).
    let levels: [(bool, bool, Keep, Keep, Keep); 15] = [
        (true, true, Keep::Full, Keep::Full, Keep::Full),
        (false, true, Keep::Full, Keep::Full, Keep::Full),
        (false, false, Keep::Full, Keep::Full, Keep::Full),
        (false, false, Keep::Short, Keep::Full, Keep::Full),
        (false, false, Keep::Short, Keep::Full, Keep::Short),
        (false, false, Keep::Short, Keep::Full, Keep::Tight),
        (false, false, Keep::Short, Keep::Short, Keep::Short),
        (false, false, Keep::Short, Keep::Short, Keep::Tight),
        (false, false, Keep::Short, Keep::Gone, Keep::Short),
        (false, false, Keep::Short, Keep::Gone, Keep::Tight),
        (false, false, Keep::Gone, Keep::Gone, Keep::Short),
        (false, false, Keep::Short, Keep::Gone, Keep::TinyTight),
        (false, false, Keep::Gone, Keep::Gone, Keep::Tiny),
        (false, false, Keep::Short, Keep::Gone, Keep::Gone),
        (false, false, Keep::Gone, Keep::Gone, Keep::Gone),
    ];
    // Both markers in one word, for the narrowest headers.
    let tiny: Vec<(&str, &str)> = if markers.len() > 1 {
        vec![("! insecure", "! insecure")]
    } else {
        markers.clone()
    };
    let mut out = Vec::with_capacity(levels.len());
    for (utc, with_time, button_keep, server_keep, marker_keep) in levels {
        let mut spans: Vec<Span<'static>> = Vec::new();
        if server_keep != Keep::Gone && !server.is_empty() {
            let s = if server_keep == Keep::Short {
                fit_left(server, 12)
            } else {
                server.to_owned()
            };
            spans.push(Span::styled(s, muted));
            spans.push(Span::raw(" "));
        }
        if marker_keep != Keep::Gone {
            let set = if matches!(marker_keep, Keep::Tiny | Keep::TinyTight) {
                &tiny
            } else {
                &markers
            };
            for (long, short) in set {
                let m = match marker_keep {
                    Keep::Full => (*long).to_owned(),
                    Keep::Tight | Keep::TinyTight => short.replacen("! ", "!", 1),
                    _ => (*short).to_owned(),
                };
                spans.push(Span::styled(m, Style::default().fg(theme.warn)));
                spans.push(Span::raw(" "));
            }
        }
        spans.push(Span::styled(word.clone(), word_style));
        if let (Some(at), true) = (time, with_time) {
            let clock = text::clock(at);
            let t = match (unreachable, utc) {
                (true, true) => format!(" since {clock} UTC"),
                (true, false) => format!(" since {clock}"),
                (false, true) => format!(" {clock} UTC"),
                (false, false) => format!(" {clock}"),
            };
            let style = if unreachable {
                Style::default().fg(theme.warn)
            } else {
                muted
            };
            spans.push(Span::styled(t, style));
        }
        let mut live = None;
        let shown = button.as_ref().filter(|_| button_keep != Keep::Gone);
        if let Some((long, short_text, action, active)) = shown {
            let b = if button_keep == Keep::Short {
                *short_text
            } else {
                *long
            };
            spans.push(Span::raw(" "));
            let style = if *active {
                bold(Style::default().fg(theme.accent))
            } else {
                muted
            };
            spans.push(Span::styled(b.to_owned(), style));
            if *active {
                live = Some((cells(b), action.clone()));
            }
        }
        out.push((
            spans,
            live,
            marker_keep != Keep::Gone && !markers.is_empty(),
        ));
    }
    out
}

/// One form of the server status: its spans, the live button's width and
/// action, and whether it shows the insecure markers.
type StatusForm = (Vec<Span<'static>>, Option<(usize, Action)>, bool);
