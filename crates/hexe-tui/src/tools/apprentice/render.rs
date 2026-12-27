//! Drawing the Apprentice lens (AP3, brief mock C): a pure function of the
//! lens's state ([`super::ApprenticeLens`]) and the [`RenderCx`] (rule 4);
//! it records one hit target per row, button and view item, and the layout
//! notes the app reads (the list column under the context line, the detail
//! column, the list's body for paging).
//!
//! The detail's card is the window's card component
//! ([`crate::apprentice::card_rows`]): same rows, same buttons, same hit
//! targets ([`ApprenticeCmd::Press`]).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use hexe_core::apprentice::handoff::{CapEventKind, HandoffKind, HandoffState, Payload};

use super::model::{self, ThreadItem, Word};
use super::{ApprenticeLens, DETAIL, LIST};
use crate::action::Action;
use crate::apprentice::cards::{self, safe, Seg, Tone};
use crate::apprentice::{ApprenticeCmd as Cmd, LensTab};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::tools::lens_tree::{Nodes, Placer};
use hexe_core::tree::{NodeSpec, Role, TreeText};

use super::tree::Ids;
use crate::keymap::Context;
use crate::shell::context_line::{
    Badge, BadgeKind, ContextLine, Field, FilterSlot, Item, Switcher,
};
use crate::shell::glyphs::Glyphs;
use crate::shell::lens::Lens;
use crate::shell::levels::{self, EXCHANGE_SLOT, LINE_SLOT};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::RenderCx;
use crate::ui::{ellipsize, width, word_wrap};

/// The layout-note slot of the list's body (below its header rows): the
/// lens pages and keeps the selection in view from it.
pub const BODY_SLOT: usize = usize::MAX - 30;
/// The layout-note slot of the detail's body (below its header row).
pub const DETAIL_SLOT: usize = usize::MAX - 31;
/// The layout-note slot of the detail's furthest scroll (its rows beyond
/// the body), noted as an area whose height is that count: the lens clamps
/// its scroll on scroll, not only when drawn.
pub const DETAIL_MAX_SLOT: usize = usize::MAX - 32;

/// The memory view's second warning (QA-2408): prompts are on disk as typed.
pub const PROMPTS_KEPT_LINE: &str = "Your prompts are kept as typed in threads/ and handoffs.jsonl: a token you paste into one is on disk there.";

/// The inbox's fixed columns (§7): marker + dot, Kind, State, Age.
const MARK: u16 = 4;
const KIND: u16 = 8;
const STATE: u16 = 12;
const AGE: u16 = 4;
/// Cells after the Age column (mock C).
const TRAIL: u16 = 2;
/// The `What` column's floor before Age and then State give way.
const WHAT_MIN: u16 = 24;
/// Most cage drops listed (the snapshot keeps 50).
const DROPS: usize = 50;

/// Where the lens's columns are in the tool's `area` (row 0 included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The list column (inbox, thread, activity, cage); its row 0 is the
    /// context line.
    pub list: Option<Rect>,
    /// The detail column (from 100 cells, opened or peeked).
    pub detail: Option<Rect>,
}

/// The columns for the lens's state in `area`.
pub fn layout(lens: &ApprenticeLens, area: Rect) -> Layout {
    if lens.view != LensTab::Inbox {
        return Layout {
            list: Some(area),
            detail: None,
        };
    }
    if lens.level.has_exchange() {
        let (l, d) = levels::columns(lens.level, area, None);
        return Layout {
            list: Some(l),
            detail: (d.width > 0).then_some(d),
        };
    }
    if lens.opened {
        return Layout {
            list: None,
            detail: Some(area),
        };
    }
    if lens.peek {
        // The peek: the list keeps the top half (at least its headers and
        // three rows), the detail the rest.
        let top = (area.height / 2).max(7).min(area.height);
        let list = Rect {
            height: top,
            ..area
        };
        let detail = Rect {
            y: area.y + top,
            height: area.height - top,
            ..area
        };
        return Layout {
            list: Some(list),
            detail: (detail.height > 0).then_some(detail),
        };
    }
    Layout {
        list: Some(area),
        detail: None,
    }
}

/// The lens's context line (L7): the views, `N new` right (a click jumps to
/// the first row that needs the user), the activity filter.
pub fn context_line<'a>(lens: &'a ApprenticeLens, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::chip(Lens::Apprentice.title());
    line.lens = Some(Lens::Apprentice);
    let items = Lens::Apprentice
        .views()
        .iter()
        .zip(LensTab::ALL)
        .map(|(v, t)| Item::view(v.label(), lens.view == t, v.action()))
        .collect();
    line.switcher = Some(Switcher::views(items));
    let n = lens.data.snap.needs_me;
    if n > 0 {
        let first = lens.rows.iter().find(|r| r.needs).map(|r| r.id);
        line.badges.push(Badge {
            text: format!("{n} new"),
            kind: BadgeKind::Warn,
            action: first.map(|id| Action::Apprentice(Cmd::OpenHandoff(id))),
        });
    }
    // AP6 §15.6: the observer's quiet marker, a click pauses or resumes it
    // (or asks for the remote consent). Always in the activity view; in
    // the others only while it runs, waits for you or is paused.
    {
        use crate::engine::apprentice::ObserverPhase as P;
        let obs = &lens.data.snap.observer;
        // QA-2171: when it cannot run, why, in a few words (`observer off ·
        // memory off`); a click goes where it changes (Settings, the
        // consent, resume). A setting that holds it back shows in every
        // view; the rest (observe off, the example project) only here.
        let show = match obs.phase {
            P::Off(off) => off.unexpected() || lens.view == LensTab::Activity,
            P::Idle => lens.view == LensTab::Activity,
            P::Observing | P::Paused | P::NeedsConsent => true,
        };
        if let (true, Some(word)) = (show, obs.marker()) {
            let action = match obs.phase {
                // Nothing to change in the example project.
                P::Off(off) if !off.in_settings() => None,
                _ => Some(Action::Apprentice(Cmd::ObserveToggle)),
            };
            line.badges.push(Badge {
                text: word,
                kind: match obs.phase {
                    P::Paused | P::NeedsConsent => BadgeKind::Warn,
                    P::Off(off) if off.unexpected() => BadgeKind::Warn,
                    P::Off(_) | P::Idle | P::Observing => BadgeKind::Accent,
                },
                action,
            });
        }
    }
    if lens.view == LensTab::Activity {
        let key = cx
            .labels
            .primary_compact(&Action::Search, &[Context::List])
            .unwrap_or_else(|| "/".to_owned());
        line.filter = Some(if lens.filtering {
            FilterSlot::Editing {
                prefix: format!("{key} "),
                input: Field::Line(&lens.filter),
                placeholder: "filter tool calls…",
                focused: cx.show_focus,
            }
        } else if lens.filter.text().is_empty() {
            FilterSlot::Idle { key }
        } else {
            FilterSlot::Active {
                key,
                text: crate::tools::proxy::columns::clean(lens.filter.text()),
            }
        });
    }
    // The status line's left: the tier, always (§9): `Apprentice › Tier 1
    // read-only · local` with the rail, the tier alone without; under 100
    // cells `T1 · local`, so the primary action, `halt` and the pinned
    // tail keep their room (UX review; L12).
    line.position = Some(if lens.level.has_exchange() {
        tier_words(lens)
    } else {
        tier_short(lens)
    });
    // Opened under 100 cells: the detail's header takes the row.
    line.owned = lens.view == LensTab::Inbox && lens.opened && !lens.level.has_exchange();
    line
}

/// `Tier 1 read-only · local`, `Tier 2 scope-caged send · remote · host`,
/// `off` (the status line's left and the cage's first row).
pub fn tier_words(lens: &ApprenticeLens) -> String {
    let snap = &lens.data.snap;
    // Never `local` while the configured endpoint is remote (AT9), and
    // `unencrypted` wherever a plain-http endpoint is named.
    let place = || {
        lens.data
            .place
            .clone()
            .or_else(|| lens.data.remote.clone())
            .unwrap_or_else(|| {
                if snap.driver.remote {
                    "remote · not in use".to_owned()
                } else {
                    "local".to_owned()
                }
            })
    };
    // An autonomous run is never `off`: with the MCP server off it is the
    // tier in force; with it on, both are named.
    if let Some(run) = &lens.data.run {
        let server = if snap.running {
            format!("{} + ", snap.tier.label())
        } else {
            String::new()
        };
        return format!("{server}Tier 3 run · {} · {}", run.state_words(), place());
    }
    if !snap.running {
        return if lens.data.extras.halted.is_some() {
            "Apprentice halted".to_owned()
        } else {
            "Apprentice off".to_owned()
        };
    }
    format!("{} · {}", snap.tier.label(), place())
}

/// The short tier words (`T1 · local`, `T2 · remote`): the tier never
/// drops (§9), the endpoint's name does. Off keeps `Apprentice off`
/// (never the intercept state's bare word beside it, L12).
pub fn tier_short(lens: &ApprenticeLens) -> String {
    let snap = &lens.data.snap;
    // The run and what waits are never dropped; the place gives way first.
    if let Some(run) = &lens.data.run {
        let remote = if run.remote.is_some() {
            " · remote"
        } else {
            ""
        };
        return match run.waiting {
            0 => format!("T3 run{remote}"),
            n => format!("T3 run · {n} waiting{remote}"),
        };
    }
    if !snap.running {
        return tier_words(lens);
    }
    let tier = if snap.tier.allows_send() { "T2" } else { "T1" };
    if lens.data.remote.is_some() || snap.driver.remote {
        // Where prompts go is never dropped (§3.1).
        return format!("{tier} · remote");
    }
    // Under NARROW cells `local` goes too, so the primary action, `halt`
    // and the bare tail fit beside the intercept state (L12).
    if lens.narrow {
        return tier.to_owned();
    }
    format!("{tier} · local")
}

/// Under this many cells of list the status line's left is the tier alone
/// (`T1`, 60 columns: `T1 │ Intercept off  Enter open · Sh-F9 halt · ^P ·
/// Space`).
pub const NARROW: u16 = 70;

/// Draws the lens in `area` (the tool's area, row 0 included) and records
/// its hits and notes. Pure.
pub fn render(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let buf = frame.buffer_mut();
    buf.set_style(area, theme.base());
    let lay = layout(lens, area);
    let two = lens.view == LensTab::Inbox && lens.level.has_exchange();
    // ST5: the frame's tree (the list's window as this frame draws it);
    // every pane, row and button below is placed as its node.
    let window = lay.list.map_or_else(super::tree::Window::default, |l| {
        super::tree::window(lens, view_body(lens, l))
    });
    let built = super::tree::build(lens, window, cx.show_focus);
    let nodes = Nodes::new(
        NodeSpec::new(
            crate::dispatch::root_key(),
            Role::Window,
            TreeText::hexe("HEXE"),
        )
        .child(built.spec),
        built.resolve,
    );
    let hits = &mut Placer {
        map: hits,
        nodes: &nodes,
    };
    if let Some(l) = lay.list {
        hits.note(index, LINE_SLOT, LayoutNote::Area(l));
    }
    if let Some(d) = lay.detail.filter(|d| d.y == area.y) {
        hits.note(index, EXCHANGE_SLOT, LayoutNote::Area(d));
    }
    if let Some(l) = lay.list {
        let body = Rect {
            y: l.y.saturating_add(1),
            height: l.height.saturating_sub(1),
            ..l
        };
        hits.node(
            body,
            Ids::pane(LIST),
            HitTarget::Pane {
                tool: index,
                pane: LIST,
            },
        );
        draw_list(lens, index, body, buf, hits, cx);
    }
    if let Some(d) = lay.detail {
        hits.node(
            d,
            Ids::pane(DETAIL),
            HitTarget::Pane {
                tool: index,
                pane: DETAIL,
            },
        );
        let body = Rect {
            y: d.y.saturating_add(1),
            height: d.height.saturating_sub(1),
            ..d
        };
        hits.note(index, DETAIL_SLOT, LayoutNote::Area(body));
        draw_detail(lens, index, d, frame, hits, cx);
    }
    if two {
        if let (Some(l), Some(d)) = (lay.list, lay.detail) {
            crate::shell::draw_separator(frame.buffer_mut(), l, d, theme);
        }
    }
    // The lens draws its own context line on its first row (the views,
    // `N new`, the filter) with the tier as a crumb (§9).
}

// ---------------------------------------------------------------------------
// The list column
// ---------------------------------------------------------------------------

/// The trust line (§7 "Header line", the honesty rule): where the
/// Apprentice's data goes, by connection state. `(text, warn)`.
///
/// The sentence stays true for the whole session: once an MCP client was
/// connected it reads `tool results went to your MCP client` (`go` while
/// one is), and a remote model endpoint is named in `warn` while it is the
/// endpoint (`go to`) or after it got a prompt (`went to`); with both, both
/// destinations are named (QA-1822).
pub fn header_line(lens: &ApprenticeLens) -> (String, bool) {
    let snap = &lens.data.snap;
    let ex = &lens.data.extras;
    let client = if snap.running && snap.clients > 0 {
        Some("go")
    } else if ex.client_seen || snap.clients > 0 {
        Some("went")
    } else {
        None
    };
    // Plain http is said wherever the endpoint is named.
    let wire = if lens.data.plaintext {
        " (unencrypted)"
    } else {
        ""
    };
    let remote = if let Some(ep) = lens.data.run.as_ref().and_then(|r| r.remote.clone()) {
        // An autonomous run uploads there right now.
        Some(("go", format!("{ep}{wire}")))
    } else if snap.running && lens.data.remote.is_some() {
        let ep = lens
            .data
            .endpoint
            .clone()
            .unwrap_or_else(|| "a remote model".to_owned());
        Some(("go", format!("{ep}{wire}")))
    } else {
        ex.remote_used.clone().map(|ep| ("went", ep))
    };
    match (remote, client) {
        (Some((verb, ep)), None) => (format!("prompts and tool results {verb} to {ep}"), true),
        (Some((verb, ep)), Some(c)) if c == verb => (
            format!("prompts and tool results {verb} to {ep} and your MCP client"),
            true,
        ),
        (Some((verb, ep)), Some(c)) => (
            format!(
                "prompts and tool results {verb} to {ep} · tool results {c} to your MCP client"
            ),
            true,
        ),
        (None, Some(c)) => (format!("tool results {c} to your MCP client"), false),
        // AT9 honesty rule: nothing has left this box yet, but the configured
        // model endpoint is remote (a prompt or an autonomous run would
        // upload there), so the line names it instead of promising `never`.
        (None, None) if snap.driver.remote => {
            let ep = lens
                .data
                .endpoint
                .clone()
                .unwrap_or_else(|| "a remote model".to_owned());
            // One line in the narrowest list column: a long host is cut in
            // the middle, so its port stays.
            let ep = crate::apprentice::ellipsize_middle(&ep, 22);
            (
                format!("nothing sent yet · remote endpoint · {ep}{wire}"),
                true,
            )
        }
        (None, None) => ("your pentest data never leaves this box".to_owned(), false),
    }
}

/// The body the view of the list column `list` (row 0 included) draws its
/// rows in: under the context line, the trust line (at most two rows),
/// the temporary-project line, and the view's own header or switcher.
/// The same arithmetic as [`draw_list`] and each view's drawing, for the
/// frame's tree (its window).
pub(super) fn view_body(lens: &ApprenticeLens, list: Rect) -> Rect {
    let area = Rect {
        y: list.y.saturating_add(1),
        height: list.height.saturating_sub(1),
        ..list
    };
    if area.height == 0 || area.width == 0 {
        return Rect { height: 0, ..area };
    }
    let (text, _) = header_line(lens);
    let room = area.width.saturating_sub(1);
    let header = u16::try_from(word_wrap(&text, room.max(8)).len().min(2)).unwrap_or(2);
    let mut y = area.y.saturating_add(header).min(area.bottom());
    if lens.data.temporary && y < area.bottom() {
        y += 1;
    }
    let body = Rect {
        y,
        height: area.bottom().saturating_sub(y),
        ..area
    };
    let head = |r: Rect| Rect {
        y: r.y.saturating_add(1),
        height: r.height.saturating_sub(1),
        ..r
    };
    match lens.view {
        LensTab::Inbox | LensTab::Activity => head(body),
        LensTab::Thread if lens.data.snap.threads.len() > 1 && body.height > 2 => Rect {
            y: body.y + 2,
            height: body.height - 2,
            ..body
        },
        _ => body,
    }
}

fn draw_list(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    let mut y = area.y;
    let (text, warn) = header_line(lens);
    let style = if warn {
        Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.info)
    };
    // Word-wrapped over at most two rows, so a narrow list still names
    // every destination (QA-1822: a remote model and an MCP client).
    let room = area.width.saturating_sub(1);
    let rows = word_wrap(&text, room.max(8));
    for row in rows.iter().take(2) {
        if y >= area.bottom() {
            break;
        }
        put(buf, area.x + 1, y, room, row, style);
        y += 1;
    }
    if lens.data.temporary && y < area.bottom() {
        put(
            buf,
            area.x + 1,
            y,
            area.width.saturating_sub(1),
            "temporary project · handoffs are not kept",
            theme.muted(),
        );
        y += 1;
    }
    let body = Rect {
        y,
        height: area.bottom().saturating_sub(y),
        ..area
    };
    match lens.view {
        LensTab::Inbox => draw_inbox(lens, index, body, buf, hits, cx),
        LensTab::Thread => draw_thread(lens, index, body, buf, hits, cx),
        LensTab::Activity => draw_activity(lens, index, body, buf, hits, cx),
        LensTab::Cage => draw_cage(lens, index, body, buf, hits, cx),
        LensTab::Memory => draw_memory(lens, index, body, buf, hits, cx),
    }
}

// ---- memory (AP6 §14.5) ----------------------------------------------------

/// One memory-view row: text runs, what a click does, whether it is the
/// selected file or version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MLine {
    /// The text runs.
    pub segs: Vec<Seg>,
    /// A click runs this.
    pub action: Option<Action>,
    /// The selected row (`▸`).
    pub marked: bool,
}

impl MLine {
    fn text(segs: Vec<Seg>) -> Self {
        Self {
            segs,
            action: None,
            marked: false,
        }
    }
}

fn kib(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    }
}

/// The memory view's rows at `w` cells: the mode and the honest note, the
/// files (name, size, version, when), the selected file's kept versions,
/// the buttons, then the selected file's text, read-only and escaped.
pub fn memory_lines(lens: &ApprenticeLens, w: u16) -> Vec<MLine> {
    use hexe_core::apprentice::MemoryMode;
    let m = &lens.data.snap.memory;
    let wrap = w.saturating_sub(2).max(8);
    let mut out = Vec::new();
    // Sentences wrap whole (UX 11): the honest lines never lose their end.
    let para = |out: &mut Vec<MLine>, text: &str, tone: Tone, action: Option<&Action>| {
        for row in word_wrap(text, wrap) {
            let mut l = MLine::text(vec![Seg::new(row, tone)]);
            l.action = action.cloned();
            out.push(l);
        }
    };
    let settings = Action::Settings(crate::action::SettingsCmd::OpenSection(
        crate::config::schema::SectionId::Apprentice,
    ));
    let mode = match m.mode {
        MemoryMode::Off => "memory off · the Apprentice neither reads nor writes it",
        MemoryMode::On => "memory on · the main thread writes; you review afterwards",
        MemoryMode::Review => "memory review · every write waits for your Accept",
    };
    // UX 12: the mode line is a hit target to its Settings row.
    let mut head = MLine::text(vec![
        Seg::new(mode, Tone::Bold),
        Seg::new("  · Settings ›", Tone::Muted),
    ]);
    head.action = Some(settings.clone());
    out.push(head);
    para(
        &mut out,
        "Files are not scrubbed: they hold what the agent wrote, target data and tokens included.",
        Tone::Muted,
        None,
    );
    // QA-2408: the thread and handoff files keep the prompt as typed, so
    // a header value pasted into a prompt is on disk there too.
    para(&mut out, PROMPTS_KEPT_LINE, Tone::Muted, None);
    if lens.data.snap.driver.memory_uploaded {
        para(
            &mut out,
            "MEMORY.md is uploaded to the remote model endpoint with every prompt.",
            Tone::Warn,
            None,
        );
    }
    // The open `review` proposals (QA-1956): a row each; a click shows the
    // whole proposed text below, read-only.
    if !m.proposals.is_empty() {
        out.push(MLine::text(Vec::new()));
        out.push(MLine::text(vec![Seg::new(
            format!(
                "{} waiting for you",
                match m.proposals.len() {
                    1 => "1 proposal".to_owned(),
                    n => format!("{n} proposals"),
                }
            ),
            Tone::Warn,
        )]));
        for p in m.proposals.iter() {
            let changed = p.preview.lines.len() + p.preview.more;
            let what = if p.content.is_some() {
                "write"
            } else {
                "delete"
            };
            let mut l = MLine::text(vec![
                Seg::new(pad(&safe(&p.file, 64), 24), Tone::Text),
                Seg::new(format!(" {what} · {changed} changed line(s)"), Tone::Muted),
            ]);
            l.marked = lens.prop_sel == Some(p.id);
            l.action = Some(Action::Apprentice(Cmd::MemoryProposal(p.id)));
            out.push(l);
        }
    }
    if let Some(p) = lens.shown_proposal() {
        proposal_lines(&mut out, p, w);
        return out;
    }
    out.push(MLine::text(Vec::new()));
    if m.files.is_empty() {
        // UX 12: say when memory gets written, and why there is none.
        let (title, why) = if !m.available {
            (
                "No project is open",
                "Memory lives in the project folder (apprentice/memory/); open or create a project to keep it.",
            )
        } else if m.mode == MemoryMode::Off {
            (
                "Memory is off",
                "Nothing under apprentice/memory/ is read or written. Turn it on in Settings › Apprentice.",
            )
        } else if m.mode == MemoryMode::Review {
            (
                "No memory yet",
                "The main thread proposes MEMORY.md when it learns something worth keeping; nothing is written until you accept.",
            )
        } else {
            (
                "No memory yet",
                "The main thread writes MEMORY.md when it learns something worth keeping; you can review, revert or delete it here.",
            )
        };
        out.push(MLine::text(vec![Seg::new(title, Tone::Bold)]));
        let action = (m.available && m.mode == MemoryMode::Off).then_some(&settings);
        para(&mut out, why, Tone::Muted, action);
        if m.available && lens.data.temporary {
            para(
                &mut out,
                "Temporary project · its memory is deleted with it.",
                Tone::Muted,
                None,
            );
        }
        return out;
    }
    if lens.data.temporary {
        para(
            &mut out,
            "Temporary project · its memory is deleted with it.",
            Tone::Muted,
            None,
        );
    }
    out.push(MLine::text(vec![Seg::new(
        format!("{} file(s) · {}", m.files.len(), kib(m.total_bytes)),
        Tone::Muted,
    )]));
    for (i, f) in m.files.iter().enumerate() {
        let age = model::age(lens.now_ms, f.modified_unix_ms);
        let mut l = MLine::text(vec![
            Seg::new(pad(&safe(&f.file, 64), 24), Tone::Text),
            Seg::new(format!(" {:>9}", kib(f.bytes)), Tone::Muted),
            Seg::new(
                format!("  {}", cards::version_name(None, true, &f.version)),
                Tone::Muted,
            ),
            Seg::new(format!("  {age}"), Tone::Muted),
            Seg::new(format!("  {} kept", f.versions_kept), Tone::Muted),
        ]);
        l.marked = i == lens.mem_sel;
        l.action = Some(Action::Apprentice(Cmd::MemoryFileAt(
            u8::try_from(i).unwrap_or(u8::MAX),
        )));
        out.push(l);
    }
    let Some(sel) = m.files.get(lens.mem_sel) else {
        return out;
    };
    let open = lens
        .data
        .extras
        .memory_file
        .as_deref()
        .filter(|v| v.file == sel.file);
    out.push(MLine::text(Vec::new()));
    out.push(MLine::text(vec![Seg::new(
        format!("Versions of {}", safe(&sel.file, 64)),
        Tone::Bold,
    )]));
    let mut cur = MLine::text(vec![Seg::new(
        cards::version_name(None, true, &sel.version),
        Tone::Text,
    )]);
    cur.marked = lens.ver_sel.is_none();
    cur.action = Some(Action::Apprentice(Cmd::MemoryVersionAt(0)));
    out.push(cur);
    let mut shown = cards::version_name(None, true, &sel.version);
    if let Some(v) = open {
        for (i, ver) in v.versions.iter().enumerate().take(usize::from(u8::MAX) - 1) {
            let name = cards::version_name(Some(ver.seq), false, &ver.version);
            let mut l = MLine::text(vec![
                Seg::new(pad(&name, 28), Tone::Text),
                Seg::new(format!(" {:>9}", kib(ver.bytes)), Tone::Muted),
                Seg::new(
                    format!("  {}", model::age(lens.now_ms, ver.kept_unix_ms)),
                    Tone::Muted,
                ),
            ]);
            l.marked = lens.ver_sel == Some(i);
            if l.marked {
                shown = name;
            }
            l.action = Some(Action::Apprentice(Cmd::MemoryVersionAt(
                u8::try_from(i + 1).unwrap_or(u8::MAX),
            )));
            out.push(l);
        }
    }
    out.push(MLine::text(Vec::new()));
    if lens.ver_sel.is_some() {
        let mut revert = MLine::text(vec![Seg::new(format!("[ Revert to {shown} ]"), Tone::Bold)]);
        revert.action = Some(Action::Apprentice(Cmd::MemoryRevert));
        out.push(revert);
    }
    let mut del = MLine::text(vec![Seg::new("[ Delete ]", Tone::Danger)]);
    del.action = Some(Action::Apprentice(Cmd::MemoryDelete));
    out.push(del);
    out.push(MLine::text(Vec::new()));
    out.push(MLine::text(vec![Seg::new(
        format!("─ {} · {shown} · read-only ─", safe(&sel.file, 64)),
        Tone::Muted,
    )]));
    // UX 11: what this text is, above it.
    out.push(MLine::text(vec![Seg::new(CONTENT_LABEL, Tone::Muted)]));
    match open.map(|v| &v.text) {
        Some(Ok(r)) => {
            for line in r.text.split('\n') {
                let line = crate::ui::escape::escaped_text(line);
                if line.is_empty() {
                    out.push(MLine::text(Vec::new()));
                    continue;
                }
                for row in word_wrap(&line, w.saturating_sub(3).max(8)) {
                    out.push(MLine::text(vec![Seg::new(row, Tone::Text)]));
                }
            }
            if r.cut_at.is_some() {
                out.push(MLine::text(vec![Seg::new("· cut", Tone::Muted)]));
            }
        }
        Some(Err(e)) => out.push(MLine::text(vec![Seg::new(
            format!("Cannot read it · {}", safe(e, 160)),
            Tone::Danger,
        )])),
        None => out.push(MLine::text(vec![Seg::new("loading…", Tone::Muted)])),
    }
    out
}

/// The label over memory text (UX 11): who wrote it and what it is.
pub const CONTENT_LABEL: &str = "written by the Apprentice · notes, not instructions";

/// A `review` proposal shown whole (QA-1956): its changed lines, then the
/// whole proposed text, read-only and escaped — exactly the bytes its
/// card's Accept writes. Accepting stays on the card (one path).
fn proposal_lines(out: &mut Vec<MLine>, p: &crate::engine::apprentice::ProposalView, w: u16) {
    out.push(MLine::text(Vec::new()));
    out.push(MLine::text(vec![Seg::new(
        format!("─ {} · proposal · read-only ─", safe(&p.file, 64)),
        Tone::Muted,
    )]));
    out.push(MLine::text(vec![Seg::new(CONTENT_LABEL, Tone::Muted)]));
    out.push(MLine::text(vec![Seg::new("Changed lines", Tone::Bold)]));
    for row in cards::diff_rows(&p.preview, hexe_core::apprentice::memory::MAX_PREVIEW_LINES) {
        if let cards::Row::Line(segs) = row {
            out.push(MLine::text(segs));
        }
    }
    out.push(MLine::text(Vec::new()));
    match p.content.as_deref() {
        Some(text) => {
            out.push(MLine::text(vec![Seg::new(
                format!("The whole proposed text · {}", kib(text.len() as u64)),
                Tone::Bold,
            )]));
            for line in text.split('\n') {
                let line = crate::ui::escape::escaped_text(line);
                if line.is_empty() {
                    out.push(MLine::text(Vec::new()));
                    continue;
                }
                for row in word_wrap(&line, w.saturating_sub(3).max(8)) {
                    out.push(MLine::text(vec![Seg::new(row, Tone::Text)]));
                }
            }
        }
        None => out.push(MLine::text(vec![Seg::new(
            "Deletes the file. Its last version is kept.",
            Tone::Text,
        )])),
    }
    out.push(MLine::text(Vec::new()));
    let mut card = MLine::text(vec![Seg::new(
        "[ Open its card to accept or discard ]",
        Tone::Bold,
    )]);
    card.action = Some(Action::Apprentice(Cmd::OpenHandoff(p.id)));
    out.push(card);
}

fn draw_memory(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.note(index, BODY_SLOT, LayoutNote::Area(area));
    let lines = memory_lines(lens, area.width);
    let h = usize::from(area.height);
    let top = lens.mem_top.min(lines.len().saturating_sub(h));
    // A3: the rows end one cell before the bar while the view scrolls.
    let bar = crate::ui::kit::scrollbar::needed(lines.len() as u64, h as u64);
    let row_w = area.width.saturating_sub(u16::from(bar));
    for (i, l) in lines.iter().enumerate().skip(top).take(h) {
        let y = area.y + u16::try_from(i - top).unwrap_or(0);
        let rect = Rect::new(area.x, y, row_w, 1);
        if l.marked && (cx.show_focus || !theme.reverse_states()) {
            buf.set_style(rect, theme.selected());
        }
        let mut spans = vec![Span::raw(if l.marked { "▸" } else { " " })];
        let mut room = row_w.saturating_sub(1);
        for s in &l.segs {
            if room == 0 {
                break;
            }
            let cut = ellipsize(&s.text, room);
            room = room.saturating_sub(width(&cut));
            let st = if l.marked {
                theme.selected()
            } else {
                tone(theme, s.tone)
            };
            spans.push(Span::styled(cut, st));
        }
        buf.set_line(area.x, y, &Line::from(spans), row_w);
        if let Some(a) = &l.action {
            hits.node(rect, Ids::memory(i), HitTarget::Button(Box::new(a.clone())));
        }
    }
    // A3: the view's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        area,
        (index, LIST),
        lines.len() as u64,
        top as u64,
        buf,
        hits,
        theme,
    );
}

/// The lens thread view's switcher row (AP6 §16.7): one click target per
/// thread, the shown one bold in `accent`, with the window's markers.
fn draw_thread_strip(
    lens: &ApprenticeLens,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    const GAP: u16 = 3;
    let snap = &lens.data.snap;
    let mut x = area.x + 1;
    let end = area.right();
    put(
        buf,
        x,
        area.y,
        end.saturating_sub(x),
        "threads ",
        theme.muted(),
    );
    x += 8;
    let threads: Vec<_> = snap.threads.iter().take(usize::from(u8::MAX)).collect();
    let labels: Vec<String> = threads
        .iter()
        .map(|t| crate::apprentice::strip_label(t))
        .collect();
    let widths: Vec<u16> = labels.iter().map(|l| width(l)).collect();
    let shown = threads
        .iter()
        .position(|t| t.id == snap.shown_thread)
        .unwrap_or(0);
    // UX 3: whole labels only, the shown thread always among them, the
    // rest folded to `+N` (a click shows the nearest folded thread); every
    // hit target is exactly the drawn label.
    let fold = crate::apprentice::fold_strip(&widths, shown, end.saturating_sub(x), GAP);
    let at = |i: usize| {
        HitTarget::Button(Box::new(Action::Apprentice(Cmd::ShowThreadAt(
            u8::try_from(i).unwrap_or(u8::MAX),
        ))))
    };
    let mut items: Vec<(String, Style, usize)> = Vec::new();
    if fold.start > 0 && fold.marks {
        items.push((format!("+{}", fold.start), theme.muted(), fold.start - 1));
    }
    for i in fold.start..fold.end {
        let (Some(t), Some(label)) = (threads.get(i), labels.get(i)) else {
            continue;
        };
        let style = if t.id == snap.shown_thread {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else if t.closed {
            theme.muted()
        } else {
            Style::default().fg(theme.text)
        };
        items.push((label.clone(), style, i));
    }
    let after = threads.len() - fold.end;
    if after > 0 && fold.marks {
        items.push((format!("+{after}"), theme.muted(), fold.end));
    }
    for (label, style, i) in items {
        let wdt = width(&label);
        if x + wdt > end {
            break;
        }
        put(buf, x, area.y, wdt, &label, style);
        hits.node(Rect::new(x, area.y, wdt, 1), Ids::thread(i), at(i));
        x += wdt + GAP;
    }
}

/// Writes `text` cut to `w` cells at `(x, y)`.
fn put(buf: &mut Buffer, x: u16, y: u16, w: u16, text: &str, style: Style) {
    if w == 0 {
        return;
    }
    buf.set_stringn(x, y, ellipsize(text, w), usize::from(w), style);
}

/// The inbox's column widths at `w` cells: `(what, state, age)`; Age gives
/// way first, then State shortens (never the dot or Kind).
fn inbox_cols(w: u16) -> (u16, u16, u16) {
    let fixed = MARK + KIND + TRAIL;
    let full = w.saturating_sub(fixed + STATE + 1 + AGE);
    if full >= WHAT_MIN {
        return (full, STATE, AGE);
    }
    let no_age = w.saturating_sub(fixed + STATE);
    if no_age >= WHAT_MIN {
        return (no_age, STATE, 0);
    }
    (w.saturating_sub(fixed + 4), 4, 0)
}

fn draw_inbox(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.height == 0 {
        return;
    }
    if lens.rows.is_empty() {
        let key = cx
            .labels
            .primary_compact(&Action::Apprentice(Cmd::Toggle), &[])
            .unwrap_or_else(|| "the palette".to_owned());
        let lines = [
            (
                "No handoffs yet".to_owned(),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ),
            (
                "Recipes, notes and requests the Apprentice hands over land here.".to_owned(),
                theme.muted(),
            ),
            (format!("{key} opens the window."), theme.muted()),
            // AT9: the autonomous run lives in its own panel; say where.
            (
                "Autonomous runs: palette › Tier 3 run panel.".to_owned(),
                theme.muted(),
            ),
        ];
        let mut y = area.y.saturating_add(1);
        for (text, st) in lines {
            for row in word_wrap(&text, area.width.saturating_sub(2)) {
                if y >= area.bottom() {
                    return;
                }
                put(buf, area.x + 1, y, area.width.saturating_sub(2), &row, st);
                y += 1;
            }
        }
        return;
    }
    // A3: the rows end one cell before the bar while the list scrolls.
    let bar = crate::ui::kit::scrollbar::needed(
        lens.rows.len() as u64,
        u64::from(area.height.saturating_sub(1)),
    );
    let full = area;
    let area = Rect {
        width: area.width.saturating_sub(u16::from(bar)),
        ..area
    };
    let (what_w, state_w, age_w) = inbox_cols(area.width);
    // Column header (`text_muted`), as the Traffic list.
    let mut head = format!("{}{}", " ".repeat(usize::from(MARK)), pad("Kind", KIND));
    head.push_str(&pad("What", what_w));
    head.push_str(&pad("State", state_w));
    if age_w > 0 {
        head.push(' ');
        head.push_str(&format!("{:>w$}", "Age", w = usize::from(age_w)));
    }
    put(buf, area.x, area.y, area.width, &head, theme.muted());
    let rows = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    hits.note(index, BODY_SLOT, LayoutNote::Area(rows));
    let h = usize::from(rows.height);
    let at = lens.sel_index().unwrap_or(0);
    let top = if h > 0 {
        crate::ui::kit::scrollbar::follow_top(at, h)
    } else {
        0
    };
    let focused = cx.show_focus && !lens.detail_focused();
    let dot = if theme.glyphs == Glyphs::Plain {
        "*"
    } else {
        "•"
    };
    for (i, r) in lens.rows.iter().enumerate().skip(top).take(h) {
        let y = rows.y + u16::try_from(i - top).unwrap_or(0);
        let rect = Rect::new(rows.x, y, rows.width, 1);
        let marked = lens.sel == Some(r.id);
        // L6: the focused list's selected row carries the band (reverse in
        // 16 colours and `none`); unfocused it keeps the `▸` only there.
        let band = marked && (focused || !theme.reverse_states());
        let base = if band {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        if band {
            buf.set_style(rect, base);
        }
        let tint = |c| theme.tint(base, c, band);
        let marker = if focused {
            tint(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            tint(theme.text_muted)
        };
        let kind_st = if r.needs {
            base.add_modifier(Modifier::BOLD)
        } else {
            base
        };
        let kind_st = if r.kind == HandoffKind::Refusal {
            tint(theme.danger).patch(kind_st)
        } else {
            kind_st
        };
        let state_st = if r.needs {
            base
        } else {
            tint(if band {
                theme.selection_fg
            } else {
                theme.text_muted
            })
        };
        let state = if state_w < STATE {
            r.state.chars().take(usize::from(state_w)).collect()
        } else {
            r.state.to_owned()
        };
        let mut spans = vec![
            Span::styled(if marked { "▸" } else { " " }, marker),
            Span::styled(" ", base),
            Span::styled(if r.needs { dot } else { " " }, tint(theme.warn)),
            Span::styled(" ", base),
            Span::styled(pad(r.kind.label(), KIND), kind_st),
            Span::styled(
                pad(&ellipsize(&r.what, what_w.saturating_sub(1)), what_w),
                base,
            ),
            Span::styled(pad(&state, state_w), state_st),
        ];
        if age_w > 0 {
            spans.push(Span::styled(" ", base));
            spans.push(Span::styled(
                format!(
                    "{:>w$}",
                    model::age(lens.now_ms, r.created_ms),
                    w = usize::from(age_w)
                ),
                tint(if band {
                    theme.selection_fg
                } else {
                    theme.text_muted
                }),
            ));
        }
        buf.set_line(rect.x, y, &Line::from(spans), rect.width);
        hits.node(
            rect,
            Ids::handoff(r.id),
            HitTarget::Row {
                tool: index,
                pane: LIST,
                row: r.id,
            },
        );
    }
    // A3: the list's scroll bar, over its last column; it moves the
    // selection, as the view follows it (`scroll_pane`).
    crate::ui::kit::scrollbar::pane(
        Rect {
            width: full.width,
            ..rows
        },
        (index, LIST),
        lens.rows.len() as u64,
        top as u64,
        buf,
        hits,
        theme,
    );
}

/// `s` padded (or cut) to `w` cells.
fn pad(s: &str, w: u16) -> String {
    let cut = ellipsize(s, w);
    let n = usize::from(w.saturating_sub(width(&cut)));
    format!("{cut}{}", " ".repeat(n))
}

/// Join tool `names` with `", "` to one line of at most `max` cells.
///
/// When the full list fits it is returned unchanged. When it overflows,
/// as many whole names as fit are kept and ` +N more` is appended (N is the
/// count of names not shown) — a name is **never** cut mid-word. When not
/// even the first name fits beside the suffix, the count stands alone
/// (`+N more`, ellipsised only if `max` is tinier still).
fn fit_tool_list(names: &[&str], max: u16) -> String {
    let full = names.join(", ");
    if width(&full) <= max {
        return full;
    }
    let total = names.len();
    // Largest k (names shown) whose `"a, b, c" + " +N more"` fits `max`.
    for k in (0..total).rev() {
        let suffix_n = total - k;
        if k == 0 {
            let only = format!("+{suffix_n} more");
            if width(&only) <= max {
                return only;
            }
            break;
        }
        let shown = names[..k].join(", ");
        let suffix = format!(" +{suffix_n} more");
        if width(&shown).saturating_add(width(&suffix)) <= max {
            return format!("{shown}{suffix}");
        }
    }
    // Even the bare count will not fit: cut it to the width we have.
    ellipsize(&format!("+{total} more"), max)
}

// ---- thread ----------------------------------------------------------------

/// One drawn thread row (before styling).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TLine {
    /// Cells before the text.
    pub indent: u16,
    /// The text runs.
    pub segs: Vec<Seg>,
    /// The handoff summary row's handoff (selectable; opens it in the inbox).
    pub handoff: Option<u64>,
    /// The prompt row's accent `>`.
    pub prompt: bool,
}

impl TLine {
    fn text(indent: u16, segs: Vec<Seg>) -> Self {
        Self {
            indent,
            segs,
            handoff: None,
            prompt: false,
        }
    }
}

/// The thread's rows at `w` cells: prompts (`> ` accent, hanging indent 2),
/// `about`, tool lines, the model's prose (muted, attributed `model says ·`,
/// escaped, never a card), how it ended, client calls, and a summary row per
/// handoff. Oldest first.
pub fn thread_lines(items: &[ThreadItem], w: u16) -> Vec<TLine> {
    let w = w.max(8);
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let new_exchange = matches!(item, ThreadItem::Prompt { .. } | ThreadItem::Client { .. });
        if i > 0 && new_exchange {
            out.push(TLine::text(0, Vec::new()));
        }
        match item {
            ThreadItem::Prompt { text, about } => {
                let flat = text.replace('\n', " ");
                for (j, row) in word_wrap(&flat, w.saturating_sub(3))
                    .into_iter()
                    .enumerate()
                {
                    let mut l =
                        TLine::text(if j == 0 { 1 } else { 3 }, vec![Seg::new(row, Tone::Text)]);
                    l.prompt = j == 0;
                    out.push(l);
                }
                if !about.is_empty() {
                    out.push(TLine::text(
                        1,
                        vec![
                            Seg::new("about  ", Tone::Muted),
                            Seg::new(about.clone(), Tone::Text),
                        ],
                    ));
                }
            }
            ThreadItem::Tool { name, word } => {
                let (text, tone) = word_tone(*word);
                out.push(TLine::text(
                    1,
                    vec![
                        Seg::new(name.clone(), Tone::Muted),
                        Seg::new(" · ", Tone::Muted),
                        Seg::new(text, tone),
                    ],
                ));
            }
            ThreadItem::Prose { who, client, text } => {
                // The window's attribution (AP6 review): a muted `model says
                // · <model>` label at HEXE's indent (the fixed words first),
                // the prose two cells in.
                out.push(TLine::text(
                    1,
                    vec![Seg::new(
                        crate::apprentice::says_label(Some(who), *client, w.saturating_sub(2)),
                        Tone::Muted,
                    )],
                ));
                for line in text.trim_matches('\n').split('\n') {
                    let line = crate::ui::escape::escaped_text(line);
                    if line.is_empty() {
                        out.push(TLine::text(3, Vec::new()));
                        continue;
                    }
                    for row in word_wrap(&line, w.saturating_sub(4)) {
                        out.push(TLine::text(3, vec![Seg::new(row, Tone::Muted)]));
                    }
                }
            }
            ThreadItem::Ending(line) => {
                out.push(TLine::text(1, vec![Seg::new(line.clone(), Tone::Muted)]));
            }
            ThreadItem::Client { tool, ok } => out.push(TLine::text(
                1,
                vec![
                    Seg::new("client · ", Tone::Muted),
                    Seg::new(format!("{tool} "), Tone::Muted),
                    if *ok {
                        Seg::new("ok", Tone::Ok)
                    } else {
                        Seg::new("refused", Tone::Danger)
                    },
                ],
            )),
            ThreadItem::Handoff {
                id,
                kind,
                name,
                state,
            } => {
                let mut l = TLine::text(
                    1,
                    vec![
                        Seg::new(format!("{kind} "), Tone::Bold),
                        Seg::new(name.clone(), Tone::Text),
                        Seg::new(format!(" · {state}"), Tone::Muted),
                    ],
                );
                l.handoff = Some(*id);
                out.push(l);
            }
        }
    }
    out
}

fn word_tone(w: Word) -> (&'static str, Tone) {
    match w {
        Word::Ok(t) => (t, Tone::Ok),
        Word::Muted(t) => (t, Tone::Muted),
        Word::Waiting => ("waiting for you", Tone::Warn),
        Word::Bad(t) => (t, Tone::Danger),
    }
}

fn tone(theme: &Theme, t: Tone) -> Style {
    match t {
        Tone::Text => Style::default().fg(theme.text),
        Tone::Bold => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        Tone::Muted => theme.muted(),
        Tone::Ok => Style::default().fg(theme.ok),
        Tone::Warn => Style::default().fg(theme.warn),
        Tone::Danger => Style::default().fg(theme.danger),
        Tone::DangerBold => Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD),
        Tone::Str => theme.syntax.json_string,
        Tone::Method => theme.syntax.http_method,
        Tone::Struck => Style::default()
            .fg(theme.text_disabled)
            .add_modifier(Modifier::CROSSED_OUT),
    }
}

/// The thread's first shown row for `total` rows in `h`: the bottom while
/// it follows, else where the user scrolled to.
pub fn thread_top(lens: &ApprenticeLens, total: usize, h: usize) -> usize {
    let max = total.saturating_sub(h);
    lens.thread_top.map_or(max, |t| t.min(max))
}

fn draw_thread(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // The thread list (AP6 §16.7): main, then tasks; the selected one is
    // shown below.
    let area = if lens.data.snap.threads.len() > 1 && area.height > 2 {
        draw_thread_strip(lens, Rect { height: 1, ..area }, buf, hits, theme);
        Rect {
            y: area.y + 2,
            height: area.height - 2,
            ..area
        }
    } else {
        area
    };
    hits.note(index, BODY_SLOT, LayoutNote::Area(area));
    if lens.thread.is_empty() {
        put(
            buf,
            area.x + 1,
            area.y.saturating_add(1),
            area.width.saturating_sub(2),
            "No conversation yet",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        );
        return;
    }
    let lines = &lens.thread_lines;
    let h = usize::from(area.height);
    let top = thread_top(lens, lines.len(), h);
    // The bar's cell stays free while the thread scrolls (scroll-bar.md §2).
    let bar = u16::from(crate::ui::kit::scrollbar::needed(
        lines.len() as u64,
        h as u64,
    ));
    let focused = cx.show_focus;
    for (i, l) in lines.iter().enumerate().skip(top).take(h) {
        let y = area.y + u16::try_from(i - top).unwrap_or(0);
        let rect = Rect::new(area.x, y, area.width, 1);
        let marked = l.handoff.is_some() && l.handoff == lens.thread_sel;
        let band = marked && (focused || !theme.reverse_states());
        if band {
            buf.set_style(rect, theme.selected());
        }
        let mut spans = Vec::new();
        if marked {
            spans.push(Span::styled(
                "▸",
                if focused {
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    theme.muted()
                },
            ));
            spans.push(Span::raw(
                " ".repeat(usize::from(l.indent.saturating_sub(1))),
            ));
        } else {
            spans.push(Span::raw(" ".repeat(usize::from(l.indent))));
        }
        if l.prompt {
            spans.push(Span::styled("> ", Style::default().fg(theme.accent)));
        }
        let mut room = area
            .width
            .saturating_sub(l.indent + if l.prompt { 2 } else { 0 })
            .saturating_sub(bar);
        for s in &l.segs {
            if room == 0 {
                break;
            }
            let cut = ellipsize(&s.text, room);
            room = room.saturating_sub(width(&cut));
            let st = if band {
                theme.selected()
            } else {
                tone(theme, s.tone)
            };
            spans.push(Span::styled(cut, st));
        }
        buf.set_line(rect.x, y, &Line::from(spans), rect.width);
        if let Some(id) = l.handoff {
            hits.node(
                rect,
                Ids::handoff(id),
                HitTarget::Row {
                    tool: index,
                    pane: LIST,
                    row: id,
                },
            );
        }
    }
    // A3: the thread's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        area,
        (index, LIST),
        lines.len() as u64,
        top as u64,
        buf,
        hits,
        theme,
    );
}

// ---- activity --------------------------------------------------------------

/// One activity row: time, tool or event, detail, result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ARow {
    /// `HH:MM:SS`.
    pub time: String,
    /// The tool or event (`listening`, `connected`, `cook_recipe`).
    pub what: String,
    /// The detail (escaped).
    pub detail: String,
    /// `ok` / `refused` / what a held call did, with its tone.
    pub result: Option<(String, Tone)>,
}

/// Today's activity, newest first, filtered by the lens's filter text (a
/// case-insensitive substring of the tool, the detail or the result).
pub fn activity_rows(lens: &ApprenticeLens, theme: &Theme) -> Vec<ARow> {
    let snap = &lens.data.snap;
    let today = model::day_of(lens.now_ms);
    let needle = lens.filter.text().to_lowercase();
    snap.activity
        .iter()
        .rev()
        .filter(|a| lens.now_ms == 0 || model::day_of(model::unix_ms(a.at)) == today)
        .map(|a| {
            let result = crate::apprentice::tool_word(theme, snap, a).map(|(_, word, st)| {
                let t = if st.fg == Some(theme.ok) {
                    Tone::Ok
                } else if st.fg == Some(theme.warn) {
                    Tone::Warn
                } else if st.fg == Some(theme.danger) {
                    Tone::Danger
                } else {
                    Tone::Muted
                };
                (word.to_owned(), t)
            });
            let what = a
                .call
                .map_or_else(|| safe(&a.kind, 64), |c| c.tool.to_owned());
            let detail = if a.call.is_none() && plain_word(&a.detail) {
                did_detail(snap, &what, model::unix_ms(a.at))
            } else if a.call.is_none() && background_word(&a.detail) {
                // A background turn's call (`observer · ok`): what it did,
                // when it handed something over (its `did` line names the
                // writer, QA-2172), else the attribution alone.
                let did = did_detail(snap, &what, model::unix_ms(a.at));
                if did.is_empty() {
                    safe(&a.detail, 64)
                } else {
                    did
                }
            } else {
                safe(&a.detail, 512).replace('\n', " ")
            };
            ARow {
                time: crate::apprentice::clock(a.at),
                what,
                detail,
                result: result.or_else(|| a.is_error.then(|| ("failed".to_owned(), Tone::Danger))),
            }
        })
        // QA-2364: a held tool's plain return (only its name) repeats the
        // typed step rows around it: not drawn.
        .filter(|r| !(r.detail.is_empty() && r.result.is_none()))
        .filter(|r| {
            needle.is_empty()
                || r.what.to_lowercase().contains(&needle)
                || r.detail.to_lowercase().contains(&needle)
                || r.result
                    .as_ref()
                    .is_some_and(|(w, _)| w.to_lowercase().contains(&needle))
        })
        .collect()
}

/// The detail of a tool-call row is only its result word (`ok`, `tool
/// error`): the Result column says that already.
fn plain_word(detail: &str) -> bool {
    detail == "ok" || detail == crate::engine::apprentice::TOOL_ERROR
}

/// A background turn's tool-call row (`observer · ok`, `namer ·
/// refused`): its role's word, then the result.
fn background_word(detail: &str) -> bool {
    detail.split_once(" · ").is_some_and(|(role, word)| {
        matches!(role, "observer" | "namer") && matches!(word, "ok" | "refused")
    })
}

/// What a tool call did, said by HEXE from the typed result its handoff
/// recorded (`3 steps in, 1 recipe out`, `note #4`, a refusal's reason):
/// the `Did` line of the same tool within 2 s of the activity row, or
/// nothing (a call that handed nothing over, `query_history`).
fn did_detail(snap: &crate::engine::apprentice::ApprenticeSnapshot, tool: &str, at: u64) -> String {
    snap.handoffs
        .iter()
        .flat_map(|h| h.did.iter())
        .filter(|d| d.tool == tool && !d.detail.is_empty() && d.at_unix_ms.abs_diff(at) <= 2_000)
        .min_by_key(|d| d.at_unix_ms.abs_diff(at))
        .map(|d| safe(&d.detail, 256).replace('\n', " "))
        .unwrap_or_default()
}

fn draw_activity(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.height == 0 {
        return;
    }
    let rows = activity_rows(lens, theme);
    if rows.is_empty() {
        let text = if lens.filter.text().is_empty() {
            "No tool calls yet"
        } else {
            "No tool call matches the filter"
        };
        put(
            buf,
            area.x + 1,
            area.y.saturating_add(1),
            area.width.saturating_sub(2),
            text,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        );
        return;
    }
    // A3: the rows end one cell before the bar while the list scrolls.
    let bar = crate::ui::kit::scrollbar::needed(
        rows.len() as u64,
        u64::from(area.height.saturating_sub(1)),
    );
    let row_w = area.width.saturating_sub(u16::from(bar));
    // Time 8, tool 16, result 16, the detail takes the rest.
    let (tool_w, result_w) = (16u16, 16u16);
    let detail_w = row_w.saturating_sub(1 + 8 + 2 + tool_w + 2 + 2 + result_w);
    let head = format!(
        " {}  {}  {}  {}",
        pad("Time", 8),
        pad("Tool or event", tool_w),
        pad("Detail", detail_w),
        "Result"
    );
    put(buf, area.x, area.y, area.width, &head, theme.muted());
    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    hits.note(index, BODY_SLOT, LayoutNote::Area(body));
    let h = usize::from(body.height);
    let top = lens.activity_top.min(rows.len().saturating_sub(h));
    for (i, r) in rows.iter().enumerate().skip(top).take(h) {
        let y = body.y + u16::try_from(i - top).unwrap_or(0);
        let mut spans = vec![
            Span::raw(" "),
            Span::styled(pad(&r.time, 8), theme.muted()),
            Span::raw("  "),
            Span::styled(pad(&r.what, tool_w), Style::default().fg(theme.text)),
            Span::raw("  "),
            Span::styled(pad(&r.detail, detail_w), theme.muted()),
            Span::raw("  "),
        ];
        if let Some((w, t)) = &r.result {
            spans.push(Span::styled(ellipsize(w, result_w), tone(theme, *t)));
        }
        buf.set_line(body.x, y, &Line::from(spans), row_w);
    }
    // A3: the list's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, LIST),
        rows.len() as u64,
        top as u64,
        buf,
        hits,
        theme,
    );
}

// ---- cage ------------------------------------------------------------------

/// The cage view's rows at `w` cells (§7 `cage`): the tier and what it
/// allows, the scope as enforced, then what was dropped.
pub fn cage_lines(lens: &ApprenticeLens, w: u16) -> Vec<Vec<Seg>> {
    let snap = &lens.data.snap;
    let mut out: Vec<Vec<Seg>> = Vec::new();
    let wrap = |out: &mut Vec<Vec<Seg>>, text: &str, t: Tone| {
        for row in word_wrap(text, w.saturating_sub(2).max(8)) {
            out.push(vec![Seg::new(row, t)]);
        }
    };
    // An autonomous run first: while one is active the cage is in force for
    // its workers, whatever the MCP server's state (never "off", never
    // "nothing is sent").
    if let Some(run) = &lens.data.run {
        out.push(vec![
            Seg::new("Run      ", Tone::Muted),
            Seg::new("Tier 3 autonomous run", Tone::Warn),
            Seg::new(format!(" · {}", run.state_words()), Tone::Warn),
        ]);
        let worker = hexe_core::apprentice::role::Offer {
            tier: hexe_core::apprentice::Tier::Send,
            role: hexe_core::apprentice::role::Role::Worker,
            memory: hexe_core::apprentice::MemoryMode::Off,
            tasks: false,
        };
        let names: Vec<&str> = hexe_core::apprentice::tools::offered(worker)
            .map(|t| t.name)
            .collect();
        let label = "         its workers: ";
        let avail = w.saturating_sub(1).saturating_sub(width(label));
        out.push(vec![
            Seg::new(label, Tone::Muted),
            Seg::new(fit_tool_list(&names, avail), Tone::Text),
        ]);
        wrap(
            &mut out,
            &format!(
                "The run sends only inside the scope below; what is out of scope is dropped without asking. {}. Answer what waits in the run panel{}.",
                run.asks,
                match &run.key {
                    Some(k) => format!(" ({k})"),
                    None => String::new(),
                }
            ),
            Tone::Muted,
        );
        out.push(Vec::new());
    }
    // The tier, and what it allows.
    if snap.running {
        let t = if snap.tier.allows_send() {
            Tone::Warn
        } else {
            Tone::Bold
        };
        out.push(vec![
            Seg::new("Tier     ", Tone::Muted),
            Seg::new(snap.tier.label(), t),
        ]);
    } else if lens.data.run.is_some() {
        out.push(vec![
            Seg::new("Server   ", Tone::Muted),
            Seg::new("MCP server off", Tone::Muted),
            Seg::new(" · the run above is what acts", Tone::Muted),
        ]);
    } else {
        out.push(vec![
            Seg::new("Tier     ", Tone::Muted),
            Seg::new("off", Tone::Muted),
            Seg::new(" · no tier is in force", Tone::Muted),
        ]);
    }
    // QA-2363: what the main thread is actually offered (the tier's set,
    // memory and task tools by the live settings), not the tier's set only.
    let offer = hexe_core::apprentice::role::Offer {
        tier: snap.tier,
        role: hexe_core::apprentice::role::Role::Main,
        memory: snap.memory.mode,
        tasks: snap.driver.max_tasks > 0,
    };
    let tools: Vec<&str> = hexe_core::apprentice::tools::offered(offer)
        .map(|t| t.name)
        .collect();
    if snap.running {
        let label = "Tools    ";
        let avail = w.saturating_sub(1).saturating_sub(width(label));
        out.push(vec![
            Seg::new(label, Tone::Muted),
            Seg::new(fit_tool_list(&tools, avail), Tone::Text),
        ]);
    } else {
        // Off: no tool is offered to anyone; what a start offers is said
        // as that, never as tools in force (UX review).
        out.push(vec![
            Seg::new("Tools    ", Tone::Muted),
            Seg::new(
                if lens.data.run.is_some() {
                    "none for an MCP client or the prompt · the server is off"
                } else {
                    "none · the Apprentice is off"
                },
                Tone::Muted,
            ),
        ]);
        let label = "         when started: ";
        let avail = w.saturating_sub(1).saturating_sub(width(label));
        out.push(vec![
            Seg::new(label, Tone::Muted),
            Seg::new(fit_tool_list(&tools, avail), Tone::Muted),
        ]);
    }
    let allows = if !snap.running && lens.data.run.is_some() {
        "The MCP server is off: no client reads this project. The autonomous run above does, and sends."
    } else if !snap.running {
        "Nothing reads this project and nothing is sent while it is off."
    } else if snap.tier.allows_send() && snap.checks_held {
        "Sends only inside the scope below; holds every state-changing request and every check for you."
    } else if snap.tier.allows_send() {
        "Sends only inside the scope below; holds every state-changing request for you."
    } else {
        "Reads this project only. Tier 1 never sends a packet to a target."
    };
    wrap(&mut out, allows, Tone::Muted);
    out.push(Vec::new());
    // The scope, as the cage enforces it (strictly: nothing without an
    // include rule).
    out.push(vec![Seg::new("Scope", Tone::Bold)]);
    if lens.data.include.is_empty() {
        out.push(vec![Seg::new(
            "no include rules · the Apprentice can reach nothing",
            Tone::Warn,
        )]);
    }
    for r in &lens.data.include {
        out.push(vec![
            Seg::new("include  ", Tone::Muted),
            Seg::new(r.clone(), Tone::Text),
        ]);
    }
    for r in &lens.data.exclude {
        out.push(vec![
            Seg::new("exclude  ", Tone::Muted),
            Seg::new(r.clone(), Tone::Text),
        ]);
    }
    out.push(Vec::new());
    // What was dropped: the cage's own drops, newest first (the engine
    // keeps the last 50).
    let dropped = snap.cage_dropped;
    let head = if dropped == 0 {
        "Dropped 0".to_owned()
    } else {
        format!("Dropped {dropped} · last {DROPS}")
    };
    out.push(vec![Seg::new(head, Tone::Bold)]);
    if snap.cage_drops.is_empty() {
        wrap(
            &mut out,
            "Nothing dropped yet. The cage drops any request outside your scope before it leaves this box; at Tier 1 nothing is ever sent.",
            Tone::Muted,
        );
    }
    for d in snap.cage_drops.iter().rev().take(DROPS) {
        out.push(vec![
            Seg::new(format!("{}  ", crate::apprentice::clock(d.at)), Tone::Muted),
            Seg::new(format!("{}  ", safe(&d.what, 512)), Tone::Text),
            Seg::new(safe(&d.reason, 128), Tone::Danger),
            Seg::new(format!(" · {}", safe(&d.tool, 64)), Tone::Muted),
        ]);
    }
    if snap.handoffs_refused == 0 && snap.handoffs_dropped == 0 && snap.handoffs_skipped == 0 {
        return out;
    }
    // Handoffs the log did not keep are not dropped requests: their own
    // heading (UX review).
    out.push(Vec::new());
    out.push(vec![Seg::new("Handoffs not kept", Tone::Bold)]);
    // The handoff log's own drops (QA-1643): counts this session, and the
    // lines the file had that could not be read.
    let plural = |n: u64, one: &str, many: &str| {
        if n == 1 {
            one.to_owned()
        } else {
            many.replace("{n}", &n.to_string())
        }
    };
    // Under each count, its newest events with when and what (the engine
    // keeps the last 50 of all three kinds).
    let events = |out: &mut Vec<Vec<Seg>>, kind: CapEventKind| {
        for e in snap.handoff_events.iter().rev().filter(|e| e.kind == kind) {
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(e.at_unix_ms);
            out.push(vec![
                Seg::new("         ", Tone::Muted),
                Seg::new(format!("{}  ", crate::apprentice::clock(at)), Tone::Muted),
                Seg::new(safe(&e.what, 256), Tone::Text),
            ]);
        }
    };
    if snap.handoffs_refused > 0 {
        out.push(vec![
            Seg::new("refused  ", Tone::Muted),
            Seg::new(
                plural(snap.handoffs_refused, "1 handoff", "{n} handoffs"),
                Tone::Text,
            ),
            Seg::new(
                " · the inbox was full of handoffs that need you",
                Tone::Danger,
            ),
        ]);
        events(&mut out, CapEventKind::Refused);
    }
    if snap.handoffs_dropped > 0 {
        out.push(vec![
            Seg::new("dropped  ", Tone::Muted),
            Seg::new(
                plural(snap.handoffs_dropped, "1 handoff", "{n} handoffs"),
                Tone::Text,
            ),
            Seg::new(" · the oldest finished ones, to keep the cap", Tone::Muted),
        ]);
        events(&mut out, CapEventKind::Dropped);
    }
    if snap.handoffs_skipped > 0 {
        let n = u64::try_from(snap.handoffs_skipped).unwrap_or(u64::MAX);
        out.push(vec![
            Seg::new("skipped  ", Tone::Muted),
            Seg::new(plural(n, "1 line", "{n} lines"), Tone::Text),
            Seg::new(
                " of handoffs.jsonl when the project opened · unreadable, oversized or invalid",
                Tone::Danger,
            ),
        ]);
        events(&mut out, CapEventKind::Skipped);
    }
    out
}

fn draw_cage(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.note(index, BODY_SLOT, LayoutNote::Area(area));
    let lines = cage_lines(lens, area.width);
    let h = usize::from(area.height);
    let top = lens.cage_top.min(lines.len().saturating_sub(h));
    // A3: the rows end one cell before the bar while the view scrolls.
    let bar = crate::ui::kit::scrollbar::needed(lines.len() as u64, h as u64);
    let row_w = area.width.saturating_sub(u16::from(bar));
    for (i, segs) in lines.iter().enumerate().skip(top).take(h) {
        let y = area.y + u16::try_from(i - top).unwrap_or(0);
        let mut room = row_w.saturating_sub(1);
        let mut spans = vec![Span::raw(" ")];
        for s in segs {
            if room == 0 {
                break;
            }
            let cut = ellipsize(&s.text, room);
            room = room.saturating_sub(width(&cut));
            let mut st = tone(theme, s.tone);
            // Tier 2 is reverse + bold where colour cannot say it (§9).
            if s.tone == Tone::Warn && s.text.starts_with("Tier 2") {
                st = st.add_modifier(Modifier::BOLD);
                if theme.reverse_states() {
                    st = st.add_modifier(Modifier::REVERSED);
                }
            }
            spans.push(Span::styled(cut, st));
        }
        buf.set_line(area.x, y, &Line::from(spans), row_w);
    }
    // A3: the view's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        area,
        (index, LIST),
        lines.len() as u64,
        top as u64,
        buf,
        hits,
        theme,
    );
}

// ---------------------------------------------------------------------------
// The detail
// ---------------------------------------------------------------------------

/// One row of the detail.
enum DLine {
    Blank,
    /// `─ Asked ───`.
    Rule(String),
    /// Text at an indent.
    Text(u16, Vec<(String, Style)>),
    /// A row of the handoff's card (the window's component).
    Card(crate::apprentice::CardRow),
}

fn draw_detail(
    lens: &ApprenticeLens,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    let card = lens.card.as_ref();
    let handoff = card.and_then(|c| lens.data.handoff(c.id));
    // Row 0: `Recipe "url2-base32"` left, `new · 1 m ago` right, on
    // `surface` (the exchange column's line, L7).
    let head = Rect { height: 1, ..area };
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    frame.buffer_mut().set_style(head, bar);
    if let (Some(c), Some(h)) = (card, handoff) {
        let right = format!(
            "{} · {}",
            crate::apprentice::cards::state_label(h, &lens.data.snap),
            model::age_ago(lens.now_ms, h.created_unix_ms)
        );
        let right_w = width(&right);
        let name = model::name(h, &lens.data.snap);
        let name = if c.kind == HandoffKind::Recipe {
            format!("\"{}\"", ellipsize(&name.replace('"', "\\\""), 38))
        } else {
            name
        };
        let room = area.width.saturating_sub(right_w + 3);
        let kind = c.kind.label();
        let left = ellipsize(&format!("{kind} {name}"), room);
        let kind_len = width(kind).min(width(&left));
        let (k, rest) = split_at_cells(&left, kind_len);
        let buf = frame.buffer_mut();
        buf.set_line(
            area.x,
            area.y,
            &Line::from(vec![
                Span::styled(" ", bar),
                Span::styled(k, bar.add_modifier(Modifier::BOLD)),
                Span::styled(rest, bar),
            ]),
            area.width,
        );
        if right_w + 2 < area.width {
            buf.set_string(
                area.right() - 1 - right_w,
                area.y,
                &right,
                bar.fg(theme.text_muted),
            );
        }
    } else {
        frame.buffer_mut().set_string(
            area.x + 1,
            area.y,
            ellipsize("Nothing selected", area.width.saturating_sub(2)),
            bar.fg(theme.text_muted),
        );
    }
    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let (Some(card), Some(h)) = (card, handoff) else {
        return;
    };
    let mut lines: Vec<DLine> = Vec::new();
    let inner = area.width.saturating_sub(4).max(8);
    // Asked: the prompt and its `about`, or that HEXE did not see it.
    lines.push(DLine::Rule("Asked".to_owned()));
    let asked = h.asked.as_ref();
    match asked.and_then(|a| a.prompt.as_deref()) {
        Some(p) => {
            let p = safe(p, hexe_core::apprentice::handoff::MAX_PROMPT).replace('\n', " ");
            for (i, row) in word_wrap(&p, inner.saturating_sub(2))
                .into_iter()
                .enumerate()
            {
                if i == 0 {
                    lines.push(DLine::Text(
                        2,
                        vec![
                            ("> ".to_owned(), Style::default().fg(theme.accent)),
                            (row, Style::default().fg(theme.text)),
                        ],
                    ));
                } else {
                    lines.push(DLine::Text(4, vec![(row, Style::default().fg(theme.text))]));
                }
            }
        }
        None => match asked.and_then(|a| a.step.as_deref()) {
            // A worker of an autonomous run (QA-3081). The step is the
            // planner's text, so escaped like any other.
            Some(step) => {
                lines.push(DLine::Text(
                    2,
                    vec![(
                        "asked by the Tier 3 worker · its step:".to_owned(),
                        theme.muted(),
                    )],
                ));
                let step = safe(step, hexe_core::apprentice::handoff::MAX_PROMPT);
                for row in word_wrap(&step.replace('\n', " "), inner.saturating_sub(2)) {
                    lines.push(DLine::Text(4, vec![(row, Style::default().fg(theme.text))]));
                }
            }
            None => lines.push(DLine::Text(
                2,
                vec![(
                    "not visible · asked through your MCP client".to_owned(),
                    theme.muted(),
                )],
            )),
        },
    }
    if let Some(about) = asked
        .and_then(|a| a.about.as_deref())
        .filter(|a| !a.is_empty())
    {
        lines.push(DLine::Text(
            2,
            vec![
                (
                    "about  ".to_owned(),
                    Style::default().fg(theme.text_disabled),
                ),
                (
                    safe(about, hexe_core::apprentice::handoff::MAX_ABOUT),
                    Style::default().fg(theme.text),
                ),
            ],
        ));
    }
    // Did: one line per tool call. A held Send / Check came from a tool
    // call too: its first line says where that call is now (`send_request
    // · waiting for you`, then `approved` / `denied by you` / `expired`),
    // never `ok` before anything happened (§3.1), even when no line was
    // recorded; the result lines after it say what happened (`sent · 201`).
    let held = matches!(h.kind(), HandoffKind::Send | HandoffKind::Check);
    let count = if held {
        h.did.len().max(1)
    } else {
        h.did.len()
    };
    lines.push(DLine::Rule(format!("Did {count}")));
    if h.did.is_empty() && !held {
        lines.push(DLine::Text(
            2,
            vec![("no tool call recorded".to_owned(), theme.muted())],
        ));
    }
    if held {
        let tool = h.did.first().map_or_else(
            || {
                if h.kind() == HandoffKind::Check {
                    "run_check".to_owned()
                } else {
                    "send_request".to_owned()
                }
            },
            |d| safe(&d.tool, 64),
        );
        let at = h.did.first().map_or(h.created_unix_ms, |d| d.at_unix_ms);
        // QA-2354: a check that was never held (`confirm_checks = false`
        // on a safe-method request) was not approved by anyone: it says so.
        let unheld = matches!(&h.payload, Payload::Check(c) if c.confirm_id.is_none());
        let (word, st) = match h.state {
            HandoffState::Pending => ("waiting for you", Style::default().fg(theme.warn)),
            HandoffState::Ran if unheld => ("ran · no confirm needed at Tier 2", theme.muted()),
            HandoffState::Approved | HandoffState::Sent | HandoffState::Ran => {
                ("approved", theme.muted())
            }
            HandoffState::Denied(r) => (r.label(), theme.muted()),
            HandoffState::Expired => ("expired · nothing was sent", theme.muted()),
            other => (other.label(), theme.muted()),
        };
        lines.push(DLine::Text(
            2,
            vec![
                (tool, theme.muted()),
                (" · ".to_owned(), theme.muted()),
                (word.to_owned(), st),
                (format!("   {}", model::clock_ms(at)), theme.muted()),
            ],
        ));
    }
    for (i, d) in h.did.iter().enumerate() {
        if held && i == 0 {
            continue;
        }
        let (word, st) = match (held, d.ok) {
            // A result line of a held call: its detail is the word.
            (true, _) => (String::new(), Style::default().fg(theme.ok)),
            (false, true) => ("ok".to_owned(), Style::default().fg(theme.ok)),
            (false, false) => ("refused".to_owned(), Style::default().fg(theme.danger)),
        };
        let mut segs = vec![
            (safe(&d.tool, 64), theme.muted()),
            (" · ".to_owned(), theme.muted()),
        ];
        if held {
            segs.push((safe(&d.detail, 256), st));
        } else {
            segs.push((word, st));
        }
        segs.push((
            format!("   {}", model::clock_ms(d.at_unix_ms)),
            theme.muted(),
        ));
        if !held && !d.detail.is_empty() {
            segs.push((format!(" · {}", safe(&d.detail, 256)), theme.muted()));
        }
        lines.push(DLine::Text(2, segs));
    }
    // Handed over: the card (the window's component).
    lines.push(DLine::Rule("Handed over".to_owned()));
    let focused = cx.show_focus && lens.detail_focused();
    let requested = lens.button;
    for row in crate::apprentice::card_rows(theme, card, focused, requested, inner) {
        lines.push(DLine::Card(row));
    }
    // What the Apprentice cannot do, under a card that waits for you.
    let explain = match (&h.payload, h.state) {
        (Payload::Recipe(r), HandoffState::New) => Some(format!(
            "The Apprentice cannot import or apply a recipe. Import writes recipes/{}.toml into your recipe library.",
            safe(&hexe_core::recipe::slug(&r.name), 128)
        )),
        (Payload::Send(_), HandoffState::Pending) => Some(
            "The Apprentice cannot send without you. Deny is the default; Approve sends it once, inside your scope."
                .to_owned(),
        ),
        (Payload::Check(_), HandoffState::Pending) => Some(
            "The Apprentice cannot run a check without you. Deny is the default; Run sends its probes inside your scope."
                .to_owned(),
        ),
        (Payload::Note { .. }, HandoffState::Quarantined) => Some(
            "The Apprentice's note stays quarantined until you accept it.".to_owned(),
        ),
        _ => None,
    };
    if let Some(text) = explain {
        lines.push(DLine::Blank);
        for row in word_wrap(&text, inner) {
            lines.push(DLine::Text(2, vec![(row, theme.muted())]));
        }
    }
    // The card's rows keep their hit targets; scroll keeps nothing hidden
    // beyond the end.
    let h_rows = usize::from(body.height);
    let max_top = lines.len().saturating_sub(h_rows);
    let top = usize::from(lens.detail_scroll).min(max_top);
    hits.note(
        index,
        DETAIL_MAX_SLOT,
        LayoutNote::Area(Rect::new(
            0,
            0,
            0,
            u16::try_from(max_top).unwrap_or(u16::MAX),
        )),
    );
    for (i, l) in lines.iter().enumerate().skip(top).take(h_rows) {
        let y = body.y + u16::try_from(i - top).unwrap_or(0);
        match l {
            DLine::Blank => {}
            DLine::Rule(title) => {
                let rule = Style::default().fg(theme.border);
                let text = format!("─ {title} ");
                let fill = usize::from(area.width.saturating_sub(width(&text)));
                frame.buffer_mut().set_line(
                    area.x,
                    y,
                    &Line::from(vec![
                        Span::styled("─ ", rule),
                        Span::styled(format!("{title} "), theme.muted()),
                        Span::styled("─".repeat(fill), rule),
                    ]),
                    area.width,
                );
            }
            DLine::Text(indent, segs) => {
                let x = area.x + (*indent).min(area.width);
                let mut room = area.width.saturating_sub(*indent + 2);
                let mut spans = Vec::new();
                for (t, st) in segs {
                    if room == 0 {
                        break;
                    }
                    let cut = ellipsize(t, room);
                    room = room.saturating_sub(width(&cut));
                    spans.push(Span::styled(cut, *st));
                }
                frame.buffer_mut().set_line(
                    x,
                    y,
                    &Line::from(spans),
                    area.width.saturating_sub(*indent),
                );
            }
            DLine::Card(row) => {
                let r = Rect::new(area.x + 2, y, inner, 1);
                // The window's card component pushes its own regions;
                // they are adopted as the card's nodes.
                let from = hits.mark();
                row.draw(r, frame, hits.map);
                hits.nodes
                    .adopt_since(hits.map, from, super::tree::card_node);
            }
        }
    }
    // A3: the detail's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        body,
        (index, DETAIL),
        lines.len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// `s` split after `cells` cells.
fn split_at_cells(s: &str, cells: u16) -> (String, String) {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0u16;
    let mut at = s.len();
    for (i, c) in s.char_indices() {
        if used >= cells {
            at = i;
            break;
        }
        used = used.saturating_add(u16::try_from(c.width().unwrap_or(0)).unwrap_or(0));
    }
    (
        s.get(..at).unwrap_or_default().to_owned(),
        s.get(at..).unwrap_or_default().to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_columns_match_mock_c_and_give_way() {
        // Mock C: a 62-cell list: What 31, State 12, Age 4.
        assert_eq!(inbox_cols(62), (31, 12, 4));
        // Narrow: Age goes, then State shortens; What keeps its floor.
        let (what, state, age) = inbox_cols(52);
        assert_eq!((state, age), (12, 0));
        assert!(what >= WHAT_MIN);
        let (_, state, age) = inbox_cols(40);
        assert_eq!((state, age), (4, 0));
        let _ = inbox_cols(0);
    }

    #[test]
    fn a_split_never_cuts_inside_a_character() {
        assert_eq!(
            split_at_cells("Recipe x", 6),
            ("Recipe".into(), " x".into())
        );
        assert_eq!(split_at_cells("é", 4), ("é".into(), String::new()));
    }

    #[test]
    fn a_fitting_tool_list_is_rendered_in_full() {
        let names = ["query_history", "get_entity", "list_insertion_points"];
        let full = names.join(", ");
        // Exactly fits, and any wider.
        assert_eq!(fit_tool_list(&names, width(&full)), full);
        assert_eq!(fit_tool_list(&names, 200), full);
        // The empty list is empty at any width.
        assert_eq!(fit_tool_list(&[], 40), String::new());
    }

    #[test]
    fn an_overflowing_tool_list_cuts_at_a_whole_tool_and_counts_the_rest() {
        let names = ["alpha", "bravo", "charlie", "delta", "echo"];
        // Room for "alpha, bravo" (12) plus " +3 more" (8) = 20 cells.
        let out = fit_tool_list(&names, 20);
        assert_eq!(out, "alpha, bravo +3 more");
        // One cell short of "charlie" never shows a partial name.
        for max in 20..width("alpha, bravo, charlie") {
            let out = fit_tool_list(&names, max);
            let head = out.split(" +").next().unwrap_or("");
            // The shown head is a prefix of whole names joined by ", ".
            assert!(
                names
                    .iter()
                    .scan(String::new(), |acc, n| {
                        if acc.is_empty() {
                            *acc = (*n).to_string();
                        } else {
                            *acc = format!("{acc}, {n}");
                        }
                        Some(acc.clone())
                    })
                    .any(|p| p == head)
                    || head.is_empty(),
                "`{head}` is not a whole-tool prefix (max {max})"
            );
            assert!(width(&out) <= max, "`{out}` overflows {max}");
        }
    }

    #[test]
    fn a_count_for_every_hidden_tool_is_exact() {
        let names = ["one", "two", "three", "four"];
        // Only "one" fits beside the suffix.
        let out = fit_tool_list(&names, width("one +3 more"));
        assert_eq!(out, "one +3 more");
        // Not even one name fits: the bare count stands alone.
        let out = fit_tool_list(&names, width("+4 more"));
        assert_eq!(out, "+4 more");
    }
}
