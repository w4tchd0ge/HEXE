//! Drawing the Services view: the tree with its filter bar and legend,
//! and the detail pane. Pure functions of the tool's state; they record
//! hit regions and layout notes only. Every scan-reported string goes
//! through [`text::esc`].

use hexe_core::assets::{Host, Service};
use hexe_core::scope::ScopeStatus;
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::{text, Group, Key, Services};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::proxy::render::{empty_state, padded};
use crate::tools::tab::TabId;
use crate::tools::target::actions::{ServiceToggle, TargetCmd};
use crate::tools::target::{
    Target, View, SERVICES_PANES, SLOT_SVC_BODY, SLOT_SVC_DETAIL, SLOT_SVC_TREE, SVC_DETAIL,
    SVC_TREE,
};
use crate::tools::{border, fill_marked, pane_block, Filled, RenderCx, ToolView};

/// Chips of the filter bar, in drop order (the last drops first).
const CHIPS: [ServiceToggle; 4] = [
    ServiceToggle::InScope,
    ServiceToggle::Open,
    ServiceToggle::Closed,
    ServiceToggle::Filtered,
];

/// The filter text keeps at least this many cells before chips drop.
const MIN_TEXT: u16 = 14;

/// The filter field's placeholder.
const FILTER_PLACEHOLDER: &str = "host, port or name:http";

/// The empty state's import button.
const IMPORT_BUTTON: &str = "[ Import scan… ]";

/// The empty state's scan button (L9).
const SCAN_BUTTON: &str = "[ Scan with nmap… ]";

/// The detail's button to the service's site-map origin.
const SITE_MAP_BUTTON: &str = "[ Show in Site map ]";

/// Width of the detail pane's label column.
const LABEL_W: usize = 12;

/// Most rows one script's output takes in the detail pane.
pub const SCRIPT_ROWS: usize = 40;

/// The TLS flag.
const TLS: &str = "⚑";

/// Cells a service row's port, state and a short name take.
const SERVICE_CORE: usize = 30;

/// Cells of the port and (narrow) state columns with their gaps.
const PORT_STATE: usize = 9 + 1 + 8 + 1;

/// Cells of a service name kept ahead of the `unseen` note.
const UNSEEN_NAME: usize = 6;

/// Room from which the state column fits `open|filtered`.
const WIDE_STATE: usize = 60;

/// Marks an unvalidated hostname.
const UNVERIFIED: &str = "!";

fn chip_label(c: ServiceToggle) -> &'static str {
    match c {
        ServiceToggle::Open => "open",
        ServiceToggle::Closed => "closed",
        ServiceToggle::Filtered => "filtered",
        ServiceToggle::InScope => "scope",
        ServiceToggle::Clear => "clear",
    }
}

pub(super) fn focused(t: &Target, pane: usize, cx: &RenderCx) -> bool {
    cx.show_focus && t.modal.is_none() && t.view == View::Services && t.panes().focus() == pane
}

/// The tree pane's title: `Services · 3 hosts`, or `2 of 3 hosts` while
/// the filter hides some.
pub fn tree_title(s: &Services) -> String {
    let total = s.hosts().len();
    let shown = s
        .rows()
        .iter()
        .filter(|r| matches!(r.key, Key::Host(_)))
        .count();
    let noun = if total == 1 { "host" } else { "hosts" };
    match total {
        0 => "Services".to_owned(),
        _ if s.filter.is_active() && shown != total => {
            format!("Services · {shown} of {total} {noun}")
        }
        n => format!("Services · {n} {noun}"),
    }
}

/// The detail pane's title.
pub fn detail_title(s: &Services) -> String {
    // L6: beside the table that has the tree's place, the selected URL.
    if s.urls.is_some() && !s.urls_wide() {
        return detail_title_urls(s);
    }
    match s.selection() {
        (_, Some(svc)) => match s.selected_key() {
            Some(Key::Group(_, g)) => format!("{} · {}", text::port_proto(svc), g.label()),
            _ => format!("Service · {}", text::port_proto(svc)),
        },
        (Some(h), None) => format!("Host · {}", text::esc(&text::host_name(h))),
        (None, None) => "Details".to_owned(),
    }
}

/// The title of the selected URL's details (L6).
pub fn detail_title_urls(s: &Services) -> String {
    match s.urls.as_ref().and_then(|t| t.selected_row()) {
        Some(super::urls::UrlRow::Group { .. }) => "Group".to_owned(),
        Some(_) => "URL".to_owned(),
        None => "Details".to_owned(),
    }
}

/// Draws both panes of the Services view.
pub fn render(
    t: &Target,
    index: TabId,
    body: Rect,
    rects: &[Rect],
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    // L6: the URL table takes the detail pane when wide, else the tree's;
    // never wide under the lens (UA2). The note carries the width the
    // placement reads ([`super::Services::urls_wide`]), so under the lens
    // it stays below [`super::URLS_WIDE`] and keys follow the drawing.
    let wide = super::urls_wide_at(body.width, cx.theme.shell.is_lens());
    let placed = if wide {
        body
    } else {
        Rect {
            width: body.width.min(super::URLS_WIDE - 1),
            ..body
        }
    };
    hits.note(index, SLOT_SVC_BODY, LayoutNote::Area(placed));
    let table = t.services.urls.is_some().then(|| super::url_pane(wide));
    for (pane, rect) in rects.iter().enumerate() {
        if rect.area() == 0 {
            continue;
        }
        match pane {
            p if Some(p) == table => {
                let focused = focused(t, p, cx);
                super::url_render::render_table(t, index, p, *rect, focused, frame, hits, cx);
            }
            SVC_TREE => render_tree(t, index, *rect, frame, hits, cx),
            SVC_DETAIL => render_detail(t, index, *rect, frame, hits, cx),
            _ => {}
        }
    }
}

/// The tree's bottom-border legend, dropped from the right as room runs
/// out: `● in scope` (while an include rule is enabled), `! unverified
/// name` (while one is listed), `⚑ TLS` (while a TLS service is).
fn legend(s: &Services, width: u16, theme: &Theme) -> Option<Line<'static>> {
    let mut parts: Vec<(&'static str, &'static str, Style)> = Vec::new();
    if s.marks_shown() {
        parts.push(("●", " in scope", Style::default().fg(theme.ok)));
    }
    if s.hosts()
        .iter()
        .any(|h| h.hostnames.iter().any(|n| !text::is_valid(n)))
    {
        parts.push((
            UNVERIFIED,
            " unverified name",
            Style::default().fg(theme.warn),
        ));
    }
    if s.services().iter().any(text::shows_tls) {
        parts.push((TLS, " TLS", Style::default().fg(theme.accent)));
    }
    // `border::draw_line` keeps 3 cells free at each end.
    let room = usize::from(width.saturating_sub(6));
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for (glyph, words, style) in parts {
        let sep = if spans.is_empty() { 0 } else { 3 };
        let w = sep + columns::cells(glyph) + columns::cells(words);
        if used + w > room {
            break;
        }
        if sep > 0 {
            spans.push(Span::styled(" · ", theme.muted()));
        }
        spans.push(Span::styled(glyph, style));
        spans.push(Span::styled(words, theme.muted()));
        used += w;
    }
    (!spans.is_empty()).then(|| Line::from(spans))
}

fn render_tree(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let s = &t.services;
    let mut title = tree_title(s);
    // L10: `ffuf 3/7` while an action runs on many services.
    if let Some(p) = t.batch.progress() {
        title.push_str(&format!(" · {p}"));
    }
    let block = pane_block(&title, focused(t, SVC_TREE, cx), theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // QA-370: the hints in the empty state and the filter bar must name the
    // tree's own bindings, not a modal's. `pane_chain` reports the modal's
    // context while a form (Scan with nmap…) is open — so `Scan with nmap ·
    // n` read `· (unbound)` behind the form. Derive the hints from the
    // view's own pane chain instead.
    let chain = super::super::base_chain(t, SVC_TREE);
    if let Some(l) = legend(s, rect.width, theme) {
        border::draw_line(&l, rect, frame.buffer_mut(), theme);
    }
    if let Some(e) = s.error() {
        empty_state(
            &["Services unavailable".to_owned(), text::esc(e)],
            inner,
            frame,
            theme,
        );
        return;
    }
    if s.hosts().is_empty() && s.field.is_none() {
        if !s.loaded() && s.busy() {
            empty_state(&["Loading services…".to_owned()], inner, frame, theme);
            return;
        }
        empty_with_button(&chain, inner, frame, hits, cx);
        return;
    }
    let content = padded(inner, theme);
    // Lens (U2): the filter lives in the context line.
    let bar_rows = u16::from(!theme.shell.is_lens());
    if content.height < 1 + bar_rows || content.width < 8 {
        return;
    }
    let bar = Rect {
        height: bar_rows,
        ..content
    };
    let mut body = Rect {
        y: content.y + bar_rows,
        height: content.height - bar_rows,
        ..content
    };
    // Review should-fix 11: say which hosts the `scope` chip hides only
    // for their name (the last row(s) of the list). QA-209: the reason
    // wraps over up to two rows, so at 80 columns the "turn off scope to
    // pick them" hint is no longer cut.
    let gap = s.hidden_by_name_gap();
    if gap > 0 && body.height > 2 {
        let noun = if gap == 1 { "host" } else { "hosts" };
        let text =
            format!("{gap} {noun}: address in scope, not the name · turn off scope to pick them");
        let lines = crate::tools::target::render::wrap_rows(&text, body.width, 2);
        let rows = u16::try_from(lines.len()).unwrap_or(1).min(body.height - 2);
        if rows > 0 {
            body.height -= rows;
            for (i, line) in lines.iter().take(usize::from(rows)).enumerate() {
                let y = body.y + body.height + u16::try_from(i).unwrap_or(0);
                frame.render_widget(
                    Paragraph::new(Span::styled(line.clone(), theme.muted())),
                    Rect::new(body.x, y, body.width, 1),
                );
            }
        }
    }
    if bar.height > 0 {
        render_filter_bar(t, bar, frame, hits, cx, &chain);
    }
    hits.note(index, SLOT_SVC_TREE, LayoutNote::Area(body));
    if s.rows().is_empty() {
        let n = s.hosts().len();
        let noun = if n == 1 { "host" } else { "hosts" };
        let search = cx
            .labels
            .primary_full(&Action::Search, &chain)
            .unwrap_or_else(|| "/".to_owned());
        let clear = cx
            .labels
            .primary_full(
                &Action::Target(TargetCmd::ServicesFilter(ServiceToggle::Clear)),
                &chain,
            )
            .unwrap_or_else(|| "x".to_owned());
        empty_state(
            &[
                "No matching hosts".to_owned(),
                format!("{n} {noun} hidden by the filter"),
                format!("{search} edit · {clear} clear filters"),
            ],
            body,
            frame,
            theme,
        );
        return;
    }
    for k in 0..body.height {
        let i = s.offset() + usize::from(k);
        let Some(row) = s.rows().get(i).copied() else {
            break;
        };
        let r = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        let row_no = u64::try_from(i).unwrap_or(u64::MAX);
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: SVC_TREE,
                row: row_no,
            },
        );
        let selected = s.selected() == Some(i);
        let line = row_line(s, row, selected, r.width, theme);
        frame.render_widget(Paragraph::new(line), r);
        let indent = usize::from(row.depth).min(usize::from(body.width / 3)) * 2;
        let arrow_x = body.x + 3 + u16::try_from(indent).unwrap_or(0);
        if row.has_children && arrow_x < body.x + body.width {
            hits.push(
                Rect::new(arrow_x, r.y, 1, 1),
                HitTarget::Button(Box::new(Action::Target(TargetCmd::ServicesToggleRow(
                    row_no,
                )))),
            );
        }
    }
}

/// The empty state, then `[ Scan with nmap… ]  [ Import scan… ]`
/// below it (one row when both fit, else stacked, scan first).
fn empty_with_button(
    chain: &[crate::keymap::Context],
    inner: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let room = usize::from(inner.width.saturating_sub(2));
    let mut lines: Vec<Filled> = Vec::new();
    for l in SERVICES_PANES[SVC_TREE].empty {
        let whole = fill_marked(l, chain, &cx.labels, &cx.values);
        // Too wide with a 1-cell gutter: break before the key.
        match l.split_once(" · {") {
            Some((head, tail)) if columns::cells(&whole.text) > room => {
                lines.push(fill_marked(head, chain, &cx.labels, &cx.values));
                lines.push(fill_marked(
                    &format!("{{{tail}"),
                    chain,
                    &cx.labels,
                    &cx.values,
                ));
            }
            _ => lines.push(whole),
        }
    }
    let cells = |b: &str| u16::try_from(columns::cells(b)).unwrap_or(u16::MAX);
    let (scan_w, import_w) = (cells(SCAN_BUTTON), cells(IMPORT_BUTTON));
    let one_row = scan_w.saturating_add(2).saturating_add(import_w) <= inner.width;
    let button_rows: u16 = if one_row { 1 } else { 2 };
    // The buttons outrank the last lines (the example command, then the
    // "appear here" line): they give way when the buttons would not fit.
    while lines.len() > 2 && lines.len() + 1 + usize::from(button_rows) > usize::from(inner.height)
    {
        lines.pop();
    }
    let n = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let total = n.saturating_add(1).saturating_add(button_rows);
    let top = inner.height.saturating_sub(total) / 2;
    let text_rect = Rect {
        y: inner.y.saturating_add(top),
        height: n.min(inner.height),
        ..inner
    };
    empty_state(&lines, text_rect, frame, theme);
    let y = text_rect.y.saturating_add(n).saturating_add(1);
    let bottom = inner.y + inner.height;
    let mut button = |text: &'static str, x: u16, y: u16, cmd: TargetCmd| {
        if y >= bottom {
            return;
        }
        let w = cells(text).min(inner.width);
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text, theme.button(false, true))),
            r,
        );
        hits.push(r, HitTarget::Button(Box::new(Action::Target(cmd))));
    };
    let centred = |w: u16| inner.x + inner.width.saturating_sub(w.min(inner.width)) / 2;
    if one_row {
        let x = centred(scan_w + 2 + import_w);
        button(SCAN_BUTTON, x, y, TargetCmd::ServicesScan);
        button(IMPORT_BUTTON, x + scan_w + 2, y, TargetCmd::ServicesImport);
    } else {
        button(SCAN_BUTTON, centred(scan_w), y, TargetCmd::ServicesScan);
        button(
            IMPORT_BUTTON,
            centred(import_w),
            y.saturating_add(1),
            TargetCmd::ServicesImport,
        );
    }
}

fn state_style(state: &str, theme: &Theme) -> Style {
    if text::state_has(state, "open") {
        Style::default().fg(theme.ok)
    } else if text::state_has(state, "filtered") {
        Style::default().fg(theme.warn)
    } else {
        theme.muted()
    }
}

/// Pushes `text` in `style` if any room is left, cut to it.
pub(super) fn push(spans: &mut Vec<Span<'static>>, room: &mut usize, text: &str, style: Style) {
    if *room == 0 || text.is_empty() {
        return;
    }
    let cut = columns::fit(text, u16::try_from(*room).unwrap_or(u16::MAX));
    *room = room.saturating_sub(columns::cells(&cut));
    spans.push(Span::styled(cut, style));
}

/// One tree row.
fn row_line(
    s: &Services,
    row: super::Row,
    selected: bool,
    width: u16,
    theme: &Theme,
) -> Line<'static> {
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, selected);
    let width = usize::from(width);
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(12);
    spans.push(Span::styled(
        if selected { "▸" } else { " " },
        tint(theme.accent).add_modifier(Modifier::BOLD),
    ));
    let mark = match row.key {
        Key::Host(h) => s
            .host(h)
            .filter(|h| s.marks_shown() && s.host_scope(h) == ScopeStatus::InScope)
            .map(|_| "●"),
        _ => None,
    };
    spans.push(Span::styled(mark.unwrap_or(" "), tint(theme.ok)));
    let indent = usize::from(row.depth).min(width / 3) * 2;
    spans.push(Span::styled(" ".repeat(indent + 1), base));
    let arrow = match (row.has_children, row.expanded) {
        (true, true) => "▼",
        (true, false) => "▶",
        (false, _) => " ",
    };
    spans.push(Span::styled(arrow, tint(theme.text_muted)));
    spans.push(Span::styled(" ", base));
    let used = 3 + indent + 2;
    let mut room = width.saturating_sub(used);
    let (right, right_style): (String, Style) = match row.key {
        Key::Host(id) => {
            let Some(h) = s.host(id) else {
                return Line::from(spans);
            };
            let count = s.services_of(id).count().to_string();
            room = room.saturating_sub(count.len() + 1);
            host_spans(
                h,
                &mut spans,
                &mut room,
                base,
                tint(theme.warn),
                tint(theme.text_muted),
            );
            (count, tint(theme.text_muted))
        }
        Key::Service(id) => {
            let Some(svc) = s.service(id) else {
                return Line::from(spans);
            };
            // Not in the last scan: the row is muted and carries a text
            // note (a tint alone is invisible without colour). The note
            // outranks product and version (they are in the detail) and,
            // below that, the name's tail: `unseen` shows once port, state
            // and the first cells of the name fit.
            let gone = !svc.seen_in_last_import;
            let name_w = text::service_name(svc)
                .map(|n| columns::cells(&text::esc(&n)))
                .unwrap_or(0);
            let core = PORT_STATE + name_w;
            let note = match (gone, room) {
                (false, _) => "",
                (true, r) if r >= core.max(SERVICE_CORE) + 17 => "not in last scan",
                (true, r) if r >= PORT_STATE + name_w.min(UNSEEN_NAME) + 7 => "unseen",
                (true, _) => "",
            };
            if !note.is_empty() {
                room = room.saturating_sub(columns::cells(note) + 1);
            }
            let muted = tint(theme.text_muted);
            let (text_style, state) = if gone {
                (muted, muted)
            } else {
                (
                    base,
                    tint(state_style(&svc.state, theme).fg.unwrap_or(theme.text)),
                )
            };
            service_spans(
                svc,
                &mut spans,
                &mut room,
                text_style,
                state,
                muted,
                tint(theme.accent),
            );
            (note.to_owned(), muted)
        }
        Key::Group(sid, g) => {
            let muted = tint(theme.text_muted);
            let found =
                matches!(g, Group::Urls) && s.results(sid).is_some_and(|r| !r.urls.is_empty());
            push(
                &mut spans,
                &mut room,
                g.label(),
                if found { base } else { muted },
            );
            let note = group_note(s, sid, g);
            let unreadable =
                matches!(g, Group::Urls) && s.results(sid).is_some_and(|r| r.error.is_some());
            let note_style = if unreadable { tint(theme.warn) } else { muted };
            push(&mut spans, &mut room, &note, note_style);
            (String::new(), muted)
        }
    };
    let used_now: usize = spans.iter().map(Span::width).sum();
    let gap = width.saturating_sub(used_now + columns::cells(&right));
    spans.push(Span::styled(" ".repeat(gap), base));
    if !right.is_empty() {
        spans.push(Span::styled(right, right_style));
    }
    Line::from(spans)
}

/// What a group row says after its label. URLs: `· 3` found (`· 3 ·
/// replaying…` while a replay runs), `· loading…` while they are read,
/// `· unavailable` when they could not be, else `· none yet`. Job runs
/// and Findings are not listed here yet, so they point to where they are
/// rather than claim `none yet` (UX §15.14 #5).
pub fn group_note(s: &Services, service: hexe_core::assets::ServiceId, g: Group) -> String {
    match g {
        Group::Jobs => return " · see Tools".to_owned(),
        Group::Findings => return " · see Findings".to_owned(),
        Group::Urls => {}
    }
    let replaying = if s.is_replaying(service) {
        " · replaying…"
    } else {
        ""
    };
    match s.results(service) {
        Some(r) if r.error.is_some() => " · unavailable".to_owned(),
        Some(r) if !r.urls.is_empty() => format!(" · {}{replaying}", r.urls.len()),
        None if s.results_loading(service) => " · loading…".to_owned(),
        _ => " · none yet".to_owned(),
    }
}

/// `192.0.2.10 +1  www.example  · Linux` (or `!-oX /tmp/x` in `warn`
/// when the only names are unverified), then `· down` when not up.
fn host_spans(
    h: &Host,
    spans: &mut Vec<Span<'static>>,
    room: &mut usize,
    base: Style,
    warn: Style,
    muted: Style,
) {
    push(
        spans,
        room,
        &text::esc(&text::host_name(h)),
        base.add_modifier(Modifier::BOLD),
    );
    if h.addresses.len() > 1 {
        push(spans, room, &format!(" +{}", h.addresses.len() - 1), muted);
    }
    let named_by_address = !h.addresses.is_empty();
    match (text::first_valid(h), text::first_unverified(h)) {
        (Some(n), _) if named_by_address => {
            push(spans, room, "  ", base);
            push(spans, room, &text::esc(&n.name), base);
        }
        (None, Some(n)) => {
            push(spans, room, "  ", base);
            push(spans, room, UNVERIFIED, warn.add_modifier(Modifier::BOLD));
            push(spans, room, &text::esc(&n.name), warn);
        }
        _ => {}
    }
    if !h.state.eq_ignore_ascii_case("up") {
        push(spans, room, " · ", muted);
        push(spans, room, &text::esc(&h.state), warn);
    }
    if let Some(os) = &h.os {
        push(spans, room, " · ", muted);
        push(spans, room, &text::esc(os), muted);
    }
}

/// A state (escaped) for a column of `w` cells: `open|filtered` becomes
/// `open|flt` when it does not fit, so the state stays whole.
pub fn short_state(state: &str, w: usize) -> String {
    let full = text::esc(state);
    if columns::cells(&full) <= w {
        return full;
    }
    state
        .split('|')
        .map(|p| {
            if p.eq_ignore_ascii_case("filtered") {
                "flt".to_owned()
            } else {
                text::esc(p)
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// `443/tcp   open     ssl/http ⚑ nginx 1.24.0`.
#[allow(clippy::too_many_arguments)]
fn service_spans(
    svc: &Service,
    spans: &mut Vec<Span<'static>>,
    room: &mut usize,
    base: Style,
    state: Style,
    muted: Style,
    accent: Style,
) {
    let state_w = if *room >= WIDE_STATE { 13 } else { 8 };
    push(
        spans,
        room,
        &columns::pad(&text::port_proto(svc), 9, false),
        base,
    );
    push(spans, room, " ", base);
    push(
        spans,
        room,
        &columns::pad(
            &short_state(&svc.state, usize::from(state_w)),
            state_w,
            false,
        ),
        state,
    );
    push(spans, room, " ", base);
    if let Some(n) = text::service_name(svc) {
        push(spans, room, &text::esc(&n), base);
    }
    if text::shows_tls(svc) {
        push(spans, room, " ", base);
        push(spans, room, TLS, accent);
    }
    let product = [svc.product.as_deref(), svc.version.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if !product.is_empty() {
        push(spans, room, " ", base);
        push(spans, room, &text::esc(&product), muted);
    }
}

/// The Services view's part of the lens context line (U2): the filter and
/// its chips (as the classic filter bar holds them) and the host count.
pub(crate) fn context_parts<'a>(
    t: &'a Target,
    line: &mut crate::shell::context_line::ContextLine<'a>,
    key: &str,
    cx: &RenderCx,
) {
    use crate::shell::context_line::{Count, Field, FilterSlot, QuickChip};
    let s = &t.services;
    let filter = &s.filter;
    line.filter = Some(match &s.field {
        Some(f) => FilterSlot::Editing {
            prefix: format!("{key} "),
            input: Field::Line(f),
            placeholder: FILTER_PLACEHOLDER,
            focused: focused(t, SVC_TREE, cx),
        },
        None if !filter.text.trim().is_empty() => FilterSlot::Active {
            key: key.to_owned(),
            text: text::esc(filter.text.trim()),
        },
        None => FilterSlot::Idle {
            key: key.to_owned(),
        },
    });
    line.chips = CHIPS
        .iter()
        .map(|c| {
            // `scope` is also a view's name on this line (U2 review).
            let label = match c {
                ServiceToggle::InScope => "in scope",
                _ => chip_label(*c),
            };
            QuickChip::filter(
                label,
                filter.is_on(*c),
                Action::Target(TargetCmd::ServicesFilter(*c)),
            )
        })
        .collect();
    if filter.is_active() {
        line.chips.push(QuickChip::command(
            chip_label(ServiceToggle::Clear),
            Action::Target(TargetCmd::ServicesFilter(ServiceToggle::Clear)),
        ));
    }
    line.count = Some(Count::of(s.hosts().len() as u64, "hosts"));
}

fn render_filter_bar(
    t: &Target,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    chain: &[crate::keymap::Context],
) {
    let theme = cx.theme;
    let s = &t.services;
    let filter = &s.filter;
    let mut chips: Vec<ServiceToggle> = CHIPS.to_vec();
    let mut clear = filter.is_active().then_some(ServiceToggle::Clear);
    let chip_w = |c: &ServiceToggle| u16::try_from(chip_label(*c).len()).unwrap_or(0) + 1;
    // L10 UX §15.32 #3: while a batch runs on what the filter shows, its
    // text stays readable: the `clear` chip (`x` still clears) goes first.
    let text = filter.text.trim();
    if t.batch.running_tool().is_some() && s.field.is_none() && !text.is_empty() {
        let want = u16::try_from(8 + columns::cells(&text::esc(text))).unwrap_or(u16::MAX);
        let all: u16 = chips.iter().chain(clear.iter()).map(chip_w).sum();
        if all.saturating_add(want) > bar.width {
            clear = None;
        }
    }
    let width = |v: &[ServiceToggle]| -> u16 { v.iter().chain(clear.iter()).map(chip_w).sum() };
    while !chips.is_empty() && width(&chips).saturating_add(MIN_TEXT) > bar.width {
        chips.pop();
    }
    let cw = width(&chips).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    for c in chips.iter().chain(clear.iter()) {
        let label = chip_label(*c);
        x = x.saturating_add(1);
        let w = u16::try_from(label.len())
            .unwrap_or(0)
            .min((bar.x + bar.width).saturating_sub(x));
        let style = if *c == ServiceToggle::Clear {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if filter.is_on(*c) {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        let r = Rect::new(x, bar.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Target(TargetCmd::ServicesFilter(*c)))),
        );
        x = x.saturating_add(w);
    }
    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let line = match &s.field {
        Some(f) => {
            let prefix = "Filter: ";
            let room = usize::from(text_area.width)
                .saturating_sub(prefix.len() + 1)
                .max(1);
            let chars: Vec<char> = f.text().chars().collect();
            let start = f.caret().saturating_sub(room);
            let shown: String = chars.iter().skip(start).take(room).collect();
            // Scrolled off the left: a leading `…` signals the hidden text
            // (QA-194), overwriting the first visible glyph.
            let shown = if start > 0 {
                format!("…{}", shown.chars().skip(1).collect::<String>())
            } else {
                shown
            };
            let before: String = chars
                .get(start..f.caret().min(chars.len()))
                .unwrap_or_default()
                .iter()
                .collect();
            let caret_x = prefix.len() + columns::cells(&text::esc(&before));
            if focused(t, SVC_TREE, cx) {
                let x = text_area.x + u16::try_from(caret_x).unwrap_or(0);
                if x < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(x, text_area.y));
                }
            }
            let mut spans = vec![
                Span::styled(prefix, theme.accented()),
                Span::styled(text::esc(&shown), Style::default().fg(theme.text)),
            ];
            if f.text().is_empty() {
                spans.push(Span::styled(FILTER_PLACEHOLDER, theme.muted()));
            }
            Line::from(spans)
        }
        None if !filter.text.trim().is_empty() => Line::from(vec![
            Span::styled("Filter: ", theme.muted()),
            Span::styled(
                text::esc_fit(&filter.text, text_area.width.saturating_sub(8)),
                Style::default().fg(theme.text),
            ),
        ]),
        None => {
            let key = cx
                .labels
                .primary_compact(&Action::Search, chain)
                .unwrap_or_default();
            Line::from(vec![
                Span::styled(
                    key,
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" filter…", theme.muted()),
            ])
        }
    };
    frame.render_widget(Paragraph::new(line), text_area);
}

// ---- detail -----------------------------------------------------------------

/// How a detail span is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A section heading.
    Head,
    /// A field label or a script id.
    Label,
    /// Plain text.
    Text,
    /// Secondary text.
    Muted,
    /// A warning (unverified names, hosts that are down).
    Warn,
    /// Good news (open, in scope).
    Ok,
    /// Bad news (excluded).
    Danger,
    /// The TLS flag.
    Accent,
    /// A clickable button.
    Button,
    /// A severity word, in the theme's `severity.*` token.
    Severity(hexe_core::findings::Severity),
}

/// One line of the detail pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DLine {
    /// The text, in parts.
    pub spans: Vec<(String, Role)>,
    /// A button on this line: what it runs (its span is the one in
    /// [`Role::Button`]).
    pub button: Option<Action>,
    /// Wraps when too wide, continuation rows indented this many cells
    /// (a field's value hangs at the label column).
    pub hang: Option<usize>,
}

impl DLine {
    pub(super) fn blank() -> Self {
        Self::default()
    }

    pub(super) fn one(text: impl Into<String>, role: Role) -> Self {
        Self {
            spans: vec![(text.into(), role)],
            button: None,
            hang: None,
        }
    }

    /// The plain text (tests).
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.spans.iter().map(|(s, _)| s.as_str()).collect()
    }
}

/// `Label       value` (the label padded to [`LABEL_W`]).
pub(super) fn field(label: &str, parts: Vec<(String, Role)>) -> DLine {
    let mut spans = vec![(columns::pad(label, LABEL_W as u16, false), Role::Label)];
    spans.extend(parts);
    DLine {
        spans,
        button: None,
        hang: Some(LABEL_W),
    }
}

/// Most rows one wrapped field takes; the last is cut with `…`.
pub const FIELD_ROWS: usize = 3;

/// `l` broken into rows of `width` cells, continuation rows indented by
/// its hang, at most [`FIELD_ROWS`] (the last keeps the rest and is cut
/// when drawn). Rows break after the last space that fits, else inside a
/// word. Lines without a hang, or that fit, stay as they are.
pub(super) fn hang_wrap(l: DLine, width: usize) -> Vec<DLine> {
    use unicode_width::UnicodeWidthChar;
    let total: usize = l.spans.iter().map(|(t, _)| columns::cells(t)).sum();
    let Some(ind) = l.hang.filter(|i| total > width && width > i + 4) else {
        return vec![l];
    };
    let chars: Vec<(char, Role)> = l
        .spans
        .iter()
        .flat_map(|(t, r)| t.chars().map(move |c| (c, *r)))
        .collect();
    let mut rows: Vec<DLine> = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let first = rows.is_empty();
        let lead = if first { 0 } else { ind };
        let last = rows.len() + 1 >= FIELD_ROWS;
        // How far this row reaches, and where it breaks.
        let mut w = lead;
        let mut end = start;
        while end < chars.len() {
            let cw = chars[end].0.width().unwrap_or(0);
            if w + cw > width && !last && end > start {
                break;
            }
            w += cw;
            end += 1;
        }
        let mut next = end;
        if end < chars.len() {
            // A space past the value's first two cells (`! name` stays
            // together) and outside a button.
            let floor = if first { start + ind + 2 } else { start + 2 };
            if let Some(sp) = (floor..end)
                .rev()
                .find(|&i| chars[i].0 == ' ' && chars[i].1 != Role::Button)
            {
                end = sp;
                next = sp + 1;
                while chars.get(next).is_some_and(|(c, _)| *c == ' ') {
                    next += 1;
                }
            } else if let Some(br) = (floor..end)
                .rev()
                .find(|&i| matches!(chars[i].0, ':' | '/') && chars[i].1 != Role::Button)
            {
                // No space fit: break after a token delimiter so an
                // identifier like a CPE (`cpe:/a:openbsd:openssh:9.6p1`)
                // does not split mid-token (QA-194).
                end = br + 1;
                next = br + 1;
            }
        }
        let mut spans: Vec<(String, Role)> = Vec::new();
        if !first {
            spans.push((" ".repeat(ind), Role::Label));
        }
        for &(c, r) in &chars[start..end] {
            match spans.last_mut() {
                Some((t, lr)) if *lr == r => t.push(c),
                _ => spans.push((c.to_string(), r)),
            }
        }
        rows.push(DLine {
            spans,
            button: l.button.clone(),
            hang: None,
        });
        start = next;
    }
    rows
}

/// A continuation line under a field (blank label).
fn more(parts: Vec<(String, Role)>) -> DLine {
    field("", parts)
}

fn state_role(state: &str) -> Role {
    if text::state_has(state, "open") {
        Role::Ok
    } else if text::state_has(state, "filtered") {
        Role::Warn
    } else {
        Role::Muted
    }
}

/// The lines of the detail pane at `width` cells, for the selection.
pub fn detail_lines(t: &Target, width: u16) -> Vec<DLine> {
    let s = &t.services;
    let width = usize::from(width).max(8);
    let mut out = Vec::new();
    if s.urls.is_some() && !s.urls_wide() {
        super::url_render::detail_lines(s, &mut out);
        return out.into_iter().flat_map(|l| hang_wrap(l, width)).collect();
    }
    match (s.selection(), s.selected_key()) {
        ((_, Some(svc)), Some(Key::Group(_, g))) => group_lines(s, svc, g, &mut out),
        ((Some(h), Some(svc)), _) => service_lines(t, h, svc, width, &mut out),
        ((Some(h), None), _) => host_lines(s, h, width, &mut out),
        _ => overview_lines(s, &mut out),
    }
    out.push(DLine::blank());
    import_lines(s, width, &mut out);
    out.into_iter().flat_map(|l| hang_wrap(l, width)).collect()
}

fn overview_lines(s: &Services, out: &mut Vec<DLine>) {
    let open = s
        .services()
        .iter()
        .filter(|v| text::state_has(&v.state, "open"))
        .count();
    out.push(field(
        "Hosts",
        vec![(s.hosts().len().to_string(), Role::Text)],
    ));
    out.push(field(
        "Services",
        vec![
            (s.services().len().to_string(), Role::Text),
            (format!(" · {open} open"), Role::Muted),
        ],
    ));
    out.push(DLine::blank());
    out.push(DLine::one("Select a host or service", Role::Muted));
}

fn group_lines(s: &Services, svc: &Service, g: Group, out: &mut Vec<DLine>) {
    let [head, help] = g.empty();
    out.push(field("Service", vec![(text::port_proto(svc), Role::Text)]));
    out.push(DLine::blank());
    if g == Group::Urls {
        match s.results(svc.id) {
            Some(r) if r.error.is_some() => {
                out.push(DLine::one("URLs", Role::Head));
                out.push(DLine::one(
                    format!(
                        "  Unavailable · {}",
                        text::esc(r.error.as_deref().unwrap_or_default())
                    ),
                    Role::Warn,
                ));
                return;
            }
            Some(r) if !r.urls.is_empty() => {
                url_lines(&r.urls, r.tally.as_ref(), s.is_replaying(svc.id), out);
                return;
            }
            None if s.results_loading(svc.id) => {
                out.push(DLine::one("URLs", Role::Head));
                out.push(DLine::one("  Loading…", Role::Muted));
                return;
            }
            _ => {}
        }
    }
    out.push(DLine::one(head, Role::Head));
    if g == Group::Urls {
        out.push(DLine::one(help, Role::Muted));
        // QA-176: a run whose hits were all dropped says so.
        let note = s
            .results(svc.id)
            .and_then(|r| r.tally.as_ref())
            .and_then(text::tally_text);
        if let Some(note) = note {
            let mut l = DLine::one(format!("  {note}"), Role::Warn);
            l.hang = Some(2);
            out.push(l);
        }
    } else {
        // Indented and hung at 2 like the replay explainer, so it wraps at
        // 80×24 (UX §15.15 request 1).
        let mut l = DLine::one(format!("  {help}"), Role::Muted);
        l.hang = Some(2);
        out.push(l);
    }
}

/// The replay button of the URL list.
pub const REPLAY_BUTTON: &str = "[ Replay through hexe… ]";
/// The replay button while a replay runs (muted, inert).
pub const REPLAYING_BUTTON: &str = "Replaying…";
/// Stops a running replay (L7, S5 fold F1).
pub const STOP_BUTTON: &str = "[ Stop ]";
/// What the replay button does (wraps at its indent).
pub const REPLAY_EXPLAINER: &str = "In-scope URLs only · responses show in Logger";
/// The finding button of a weak TLS result.
pub const TLS_FINDING_BUTTON: &str = "[ Create finding ]";
/// Most URLs listed in the detail pane.
pub const URL_ROWS: usize = 500;

/// The URLs ffuf found: what the last run dropped (QA-176), the replay
/// button (inert while a replay runs) and what it does, then `status
/// length  path  → redirect` rows (in natural order, `/p2` before `/p10`).
fn url_lines(
    urls: &[hexe_core::assets::DiscoveredUrl],
    tally: Option<&hexe_core::assets::UrlTally>,
    replaying: bool,
    out: &mut Vec<DLine>,
) {
    out.push(DLine::one(format!("URLs ({})", urls.len()), Role::Head));
    if let Some(note) = tally.and_then(text::tally_text) {
        let mut l = DLine::one(format!("  {note}"), Role::Warn);
        l.hang = Some(2);
        out.push(l);
    }
    let mut line = DLine::one("  ", Role::Text);
    if replaying {
        // L7 (S5 fold F1): the running replay can be stopped.
        line.spans.push((REPLAYING_BUTTON.to_owned(), Role::Muted));
        line.spans.push((" ".to_owned(), Role::Text));
        line.spans.push((STOP_BUTTON.to_owned(), Role::Button));
        line.button = Some(Action::Target(TargetCmd::ServicesStopReplay));
    } else {
        line.spans.push((REPLAY_BUTTON.to_owned(), Role::Button));
        line.button = Some(Action::Target(TargetCmd::ServicesReplayHits));
    }
    out.push(line);
    let mut explain = DLine::one(format!("  {REPLAY_EXPLAINER}"), Role::Muted);
    explain.hang = Some(2);
    out.push(explain);
    out.push(DLine::blank());
    for u in urls.iter().take(URL_ROWS) {
        let status = u
            .status
            .map_or_else(|| "   ".to_owned(), |c| format!("{c:>3}"));
        let len = u.length.map_or_else(String::new, |l| l.to_string());
        // The path is what tells hits apart; the origin is the service's.
        let shown = hexe_core::assets::validate::http_url(&u.url)
            .map(|p| p.target)
            .unwrap_or_else(|_| u.url.clone());
        let mut spans = vec![
            (format!("  {status}  "), status_role(u.status)),
            (format!("{len:>7}  "), Role::Muted),
            (text::esc(&shown), Role::Text),
        ];
        if let Some(r) = &u.redirect {
            spans.push((format!("  → {}", text::esc(r)), Role::Muted));
        }
        out.push(DLine {
            spans,
            button: None,
            hang: Some(16),
        });
    }
    if urls.len() > URL_ROWS {
        out.push(DLine::one(
            format!("  … {} more", urls.len() - URL_ROWS),
            Role::Muted,
        ));
    }
}

fn status_role(status: Option<u16>) -> Role {
    match status {
        Some(200..=299) => Role::Ok,
        Some(300..=399) => Role::Text,
        // 401/403 stand out (auth wall / forbidden), as in the L6 table.
        Some(401 | 403) => Role::Warn,
        Some(400..=499) => Role::Muted,
        Some(500..=599) => Role::Warn,
        _ => Role::Muted,
    }
}

/// The newest TLS result of the service (sslscan), if any.
fn tls_lines(s: &Services, svc: &Service, out: &mut Vec<DLine>) {
    let Some(r) = s.results(svc.id) else { return };
    let Some(rec) = r.tls.first() else { return };
    let t = &rec.result;
    out.push(DLine::blank());
    // UX §15.17 #6: a short head, the job and time in a field that wraps.
    out.push(DLine::one("TLS scan", Role::Head));
    out.push(last_run(rec.job_id, rec.at));
    let protocols = t.enabled_protocols();
    out.push(field(
        "Protocols",
        vec![(
            if protocols.is_empty() {
                "none reported".to_owned()
            } else {
                text::esc(&protocols.join(" "))
            },
            Role::Text,
        )],
    ));
    out.push(field(
        "Ciphers",
        vec![(
            format!(
                "{} accepted{}",
                t.ciphers.len(),
                if t.truncated { " (list cut)" } else { "" }
            ),
            Role::Text,
        )],
    ));
    if let Some(c) = &t.cert {
        // Playtest I2: the names the certificate is for are set off from
        // the rest (their own labels, the accent colour), the alternative
        // names counted and cut to a few.
        if let Some(v) = c.subject.as_deref() {
            out.push(field("Subject", vec![(text::esc(v), Role::Accent)]));
        }
        let alt = hexe_core::assets::hosts_line::alt_names(c);
        if !alt.is_empty() {
            out.push(alt_names_line(&alt));
        }
        // Playtest I3: both copy the text only; nothing is run.
        if c.subject.is_some() || !alt.is_empty() {
            for (label, cmd) in [
                (HOSTS_LINE_BUTTON, TargetCmd::ServicesCopyHostsLine),
                (HOSTS_COMMAND_BUTTON, TargetCmd::ServicesCopyHostsCommand),
            ] {
                let mut line = more(vec![(label.to_owned(), Role::Button)]);
                line.button = Some(Action::Target(cmd));
                out.push(line);
            }
        }
        for (label, value) in [
            ("Issuer", c.issuer.as_deref()),
            ("Expires", c.not_after.as_deref()),
            ("Signature", c.signature_algorithm.as_deref()),
        ] {
            if let Some(v) = value {
                out.push(field(label, vec![(text::esc(v), Role::Text)]));
            }
        }
        if let (Some(k), Some(b)) = (&c.key_type, c.key_bits) {
            out.push(field(
                "Key",
                vec![(format!("{} {b} bits", text::esc(k)), Role::Text)],
            ));
        }
    }
    if t.issues.is_empty() {
        out.push(field(
            "Issues",
            vec![(
                "none · no weak protocol, cipher or key".to_owned(),
                Role::Ok,
            )],
        ));
        return;
    }
    let issues: Vec<_> = t
        .issues
        .iter()
        .map(|i| (i.severity, i.kind.label(), i.detail.as_str()))
        .collect();
    issue_lines(&issues, out);
    let mut line = more(vec![(TLS_FINDING_BUTTON.to_owned(), Role::Button)]);
    line.button = Some(Action::Target(TargetCmd::ServicesTlsFinding));
    out.push(line);
}

/// Most alternative names one result lists (playtest I2).
pub const ALT_NAMES_SHOWN: usize = 8;
/// The button that copies the hosts-file line (playtest I3).
pub const HOSTS_LINE_BUTTON: &str = "[ Copy hosts-file line ]";
/// The button that copies the command adding that line (playtest I3).
pub const HOSTS_COMMAND_BUTTON: &str = "[ Copy command to add it ]";

/// `Alt names   12 · a.example, b.example, … · +4 more`: the count first
/// (it survives a cut), the names in the accent colour, escaped.
fn alt_names_line(alt: &[String]) -> DLine {
    let shown: Vec<String> = alt
        .iter()
        .take(ALT_NAMES_SHOWN)
        .map(|n| text::esc(n))
        .collect();
    let mut parts = Vec::new();
    if alt.len() > 1 {
        parts.push((format!("{} · ", alt.len()), Role::Muted));
    }
    parts.push((shown.join(", "), Role::Accent));
    if alt.len() > shown.len() {
        parts.push((format!(" · +{} more", alt.len() - shown.len()), Role::Muted));
    }
    field("Alt names", parts)
}

/// `Last run    job #N · <time>` (wraps like `Seen`; UX §15.17 #6).
fn last_run(job: hexe_core::jobs::JobId, at: std::time::SystemTime) -> DLine {
    field(
        "Last run",
        vec![(format!("job #{} · {}", job.0, text::stamp(at)), Role::Text)],
    )
}

/// The `Issues` rows of a result block: the severity word in the theme's
/// `severity.*` colour, padded so the kinds line up, the kind in text,
/// the detail muted (UX §15.14 #6). Wrapped rows hang under the kind so
/// the severity words stay a column (UX §15.17 #8).
fn issue_lines(issues: &[(hexe_core::findings::Severity, &str, &str)], out: &mut Vec<DLine>) {
    let sev_w = issues
        .iter()
        .map(|(sev, _, _)| columns::cells(sev.label()))
        .max()
        .unwrap_or(0);
    for (i, (sev, kind, detail)) in issues.iter().enumerate() {
        let label = if i == 0 { "Issues" } else { "" };
        let word = sev.label();
        let pad = " ".repeat(sev_w.saturating_sub(columns::cells(word)));
        let mut parts = vec![
            (word.to_owned(), Role::Severity(*sev)),
            (format!("{pad} {kind}"), Role::Text),
        ];
        if !detail.is_empty() {
            parts.push((format!(" · {}", text::esc(detail)), Role::Muted));
        }
        let mut line = field(label, parts);
        line.hang = Some(LABEL_W + sev_w + 1);
        out.push(line);
    }
}

/// The finding button of risky SMB results.
pub const SMB_FINDING_BUTTON: &str = "[ Create finding ]";
/// Most shares listed in the detail pane, per identity.
pub const SHARE_ROWS: usize = 200;
/// Widest share name column (UX §15.17 #7).
const SHARE_NAME_W: u16 = 16;
/// The permission column (`READ,WRITE`).
const SHARE_PERM_W: usize = 10;
/// A remark is dropped when fewer cells than this are left for it.
const SHARE_REMARK_MIN: usize = 6;

/// `yes`/`no` in the role a risky or safe answer gets.
fn yes_no(v: bool, risky_when: bool, yes: &str, no: &str) -> (String, Role) {
    let text = if v { yes } else { no };
    let role = if v == risky_when {
        Role::Warn
    } else {
        Role::Ok
    };
    (text.to_owned(), role)
}

/// One identity's share list: `Shares  N listed · as <who>`, then a table
/// of `name  perms  remark` (UX §15.17 #7): the name padded to the
/// widest (at most [`SHARE_NAME_W`], cut with `…`), the permission to
/// [`SHARE_PERM_W`], the remark muted and cut at the pane edge, never
/// wrapped, and left out when fewer than [`SHARE_REMARK_MIN`] cells are
/// left.
fn share_lines(list: &hexe_core::assets::SmbShares, width: usize, out: &mut Vec<DLine>) {
    let mut parts = vec![(
        format!(
            "{} listed{}",
            list.shares.len(),
            if list.truncated { " (list cut)" } else { "" }
        ),
        Role::Text,
    )];
    if let Some(l) = &list.listed_as {
        parts.push((format!(" · as {}", text::esc(&l.who())), Role::Muted));
    }
    out.push(field("Shares", parts));
    let shown: Vec<(String, &hexe_core::assets::SmbShare)> = list
        .shares
        .iter()
        .take(SHARE_ROWS)
        .map(|sh| (columns::fit(&text::esc(&sh.name), SHARE_NAME_W), sh))
        .collect();
    let name_w = shown
        .iter()
        .map(|(n, _)| columns::cells(n))
        .max()
        .unwrap_or(0);
    let room = width.saturating_sub(LABEL_W + name_w + 2 + SHARE_PERM_W + 2);
    for (name, share) in shown {
        let perms = match (share.read, share.write) {
            (true, true) => "READ,WRITE",
            (true, false) => "READ",
            (false, true) => "WRITE",
            (false, false) => "—",
        };
        let role = if share.write { Role::Warn } else { Role::Text };
        let pad = " ".repeat(name_w.saturating_sub(columns::cells(&name)));
        let mut spans = vec![
            (" ".repeat(LABEL_W), Role::Label),
            (format!("{name}{pad}  "), Role::Text),
            (perms.to_owned(), role),
        ];
        if let Some(rm) = share.remark.as_deref().filter(|_| room >= SHARE_REMARK_MIN) {
            let gap = " ".repeat(SHARE_PERM_W.saturating_sub(columns::cells(perms)) + 2);
            let rm = columns::fit(&text::esc(rm), u16::try_from(room).unwrap_or(u16::MAX));
            spans.push((format!("{gap}{rm}"), Role::Muted));
        }
        // No hang: a share row is cut, never wrapped.
        out.push(DLine {
            spans,
            button: None,
            hang: None,
        });
    }
    if list.shares.len() > SHARE_ROWS {
        out.push(more(vec![(
            format!("… {} more", list.shares.len() - SHARE_ROWS),
            Role::Muted,
        )]));
    }
}

/// The SMB results of the service (nxc, S7), every run folded: the head
/// with the verdict (`SMB · 4 nxc runs · 1 High`), the last run, host
/// info, signing, SMBv1, sessions, one share table per identity, a run a
/// parser cap cut, then the issues and the finding button.
fn smb_lines(s: &Services, svc: &Service, width: usize, out: &mut Vec<DLine>) {
    let Some(r) = s.results(svc.id) else { return };
    let sm = &r.smb;
    if sm.is_empty() {
        return;
    }
    out.push(DLine::blank());
    let newest = [
        sm.signing_required.as_ref().map(|v| (v.job_id, v.at)),
        sm.smbv1.as_ref().map(|v| (v.job_id, v.at)),
        sm.os.as_ref().map(|v| (v.job_id, v.at)),
        sm.name.as_ref().map(|v| (v.job_id, v.at)),
        sm.null_session.as_ref().map(|v| (v.job_id, v.at)),
        sm.guest_session.as_ref().map(|v| (v.job_id, v.at)),
        sm.shares_error.as_ref().map(|v| (v.job_id, v.at)),
        sm.cut.as_ref().map(|v| (v.job_id, v.at)),
    ]
    .into_iter()
    .flatten()
    .chain(sm.shares.iter().map(|v| (v.job_id, v.at)))
    .max_by_key(|(_, at)| *at);
    let issues = sm.issues();
    // UX §15.17 #6 and F8: a short head that keeps the verdict in view
    // (the issues are below the fold at 80×24).
    let mut head = vec![(
        match sm.runs {
            1 => "SMB · nxc".to_owned(),
            n => format!("SMB · {n} nxc runs"),
        },
        Role::Head,
    )];
    if let Some(worst) = issues.first().map(|i| i.severity) {
        let n = issues.iter().filter(|i| i.severity == worst).count();
        head.push((" · ".to_owned(), Role::Head));
        head.push((format!("{n} {}", worst.label()), Role::Severity(worst)));
    }
    out.push(DLine {
        spans: head,
        button: None,
        hang: None,
    });
    if let Some((job, at)) = newest {
        out.push(last_run(job, at));
    }
    for (label, value) in [
        ("OS", sm.os.as_ref()),
        ("Name", sm.name.as_ref()),
        ("Domain", sm.domain.as_ref()),
    ] {
        if let Some(v) = value {
            out.push(field(label, vec![(text::esc(&v.value), Role::Text)]));
        }
    }
    if let Some(v) = &sm.signing_required {
        out.push(field(
            "Signing",
            vec![yes_no(v.value, false, "required", "not required")],
        ));
    }
    if let Some(v) = &sm.smbv1 {
        out.push(field(
            "SMBv1",
            vec![yes_no(v.value, true, "enabled", "disabled")],
        ));
    }
    // UX §15.17 #9: one row; a side never tested is left out.
    let mut sessions: Vec<(String, Role)> = Vec::new();
    for (who, v) in [("null", &sm.null_session), ("guest", &sm.guest_session)] {
        if let Some(v) = v {
            if !sessions.is_empty() {
                sessions.push((" · ".to_owned(), Role::Muted));
            }
            sessions.push((format!("{who} "), Role::Text));
            sessions.push(yes_no(v.value, true, "allowed", "refused"));
        }
    }
    if !sessions.is_empty() {
        out.push(field("Sessions", sessions));
    }
    for sh in &sm.shares {
        share_lines(&sh.value, width, out);
    }
    if let Some(e) = &sm.shares_error {
        out.push(field(
            "Shares",
            vec![(format!("not listed · {}", text::esc(&e.value)), Role::Muted)],
        ));
    }
    if let Some(c) = &sm.cut {
        // QA-183: a parser cap stopped reading; say where the rest is.
        out.push(field(
            "Output",
            vec![
                ("(cut)".to_owned(), Role::Warn),
                (
                    format!(
                        " · job #{} hit a parser cap · its raw output is in Jobs",
                        c.job_id.0
                    ),
                    Role::Muted,
                ),
            ],
        ));
    }
    if issues.is_empty() {
        out.push(field(
            "Issues",
            vec![("none · nothing risky reported".to_owned(), Role::Ok)],
        ));
        return;
    }
    let rows: Vec<_> = issues
        .iter()
        .map(|i| (i.severity, i.kind.label(), i.detail.as_str()))
        .collect();
    issue_lines(&rows, out);
    let mut line = more(vec![(SMB_FINDING_BUTTON.to_owned(), Role::Button)]);
    line.button = Some(Action::Target(TargetCmd::ServicesSmbFinding));
    out.push(line);
}

/// The Scope field of a host or service (QA-142): when the addresses are
/// in scope but the name tools target is not, it says which name, since
/// a run would ask.
fn host_scope_parts(s: &Services, h: &Host) -> Vec<(String, Role)> {
    match s.scope_gap(h) {
        Some(name) => vec![(
            format!(
                "{} not in scope · tools target it, so runs ask · a adds it",
                text::esc(&name)
            ),
            Role::Muted,
        )],
        None => scope_parts(s.host_scope(h), s.marks_shown()),
    }
}

fn scope_parts(status: ScopeStatus, marks: bool) -> Vec<(String, Role)> {
    match status {
        ScopeStatus::InScope => vec![("● in scope".to_owned(), Role::Ok)],
        ScopeStatus::Excluded => vec![("excluded · tools never run".to_owned(), Role::Danger)],
        ScopeStatus::OutOfScope if marks => {
            vec![("not in scope · tools ask first".to_owned(), Role::Muted)]
        }
        ScopeStatus::OutOfScope => {
            vec![("no include rule · tools ask first".to_owned(), Role::Muted)]
        }
    }
}

fn host_lines(s: &Services, h: &Host, width: usize, out: &mut Vec<DLine>) {
    for (i, a) in h.addresses.iter().enumerate() {
        let label = if i == 0 { "Address" } else { "" };
        out.push(field(label, vec![(a.to_string(), Role::Text)]));
    }
    if let Some(mac) = &h.mac {
        out.push(field("MAC", vec![(text::esc(mac), Role::Text)]));
    }
    name_lines(h, out);
    if let Some(os) = &h.os {
        let mut parts = vec![(text::esc(os), Role::Text)];
        if let Some(a) = h.os_accuracy {
            parts.push((format!(" ({a}%)"), Role::Muted));
        }
        out.push(field("OS", parts));
    }
    for c in &h.os_cpe {
        out.push(field("OS CPE", vec![(text::esc(c), Role::Muted)]));
    }
    let state_role = if h.state.eq_ignore_ascii_case("up") {
        Role::Ok
    } else {
        Role::Warn
    };
    out.push(field("State", vec![(text::esc(&h.state), state_role)]));
    out.push(field("Scope", host_scope_parts(s, h)));
    out.push(field(
        "Seen",
        vec![(
            format!(
                "{} → {}",
                text::stamp(h.first_seen),
                text::stamp(h.last_seen)
            ),
            Role::Text,
        )],
    ));
    let all = s.services_of(h.id).count();
    let open = s
        .services_of(h.id)
        .filter(|v| text::state_has(&v.state, "open"))
        .count();
    out.push(field(
        "Services",
        vec![
            (all.to_string(), Role::Text),
            (format!(" · {open} open"), Role::Muted),
        ],
    ));
    if !h.notes.is_empty() {
        out.push(field("Notes", vec![(text::esc(&h.notes), Role::Text)]));
    }
    if !h.scripts.is_empty() {
        out.push(DLine::blank());
        out.push(DLine::one("Host scripts", Role::Head));
        script_lines(&h.scripts, width, out);
    }
}

/// Every name: validated ones plain, others marked `!` in `warn` with
/// `unverified`.
fn name_lines(h: &Host, out: &mut Vec<DLine>) {
    for (i, n) in h.hostnames.iter().enumerate() {
        let label = if i == 0 { "Names" } else { "" };
        let source = n.source.as_str();
        let parts = if text::is_valid(n) {
            vec![
                (text::esc(&n.name), Role::Text),
                (format!("  {source}"), Role::Muted),
            ]
        } else {
            vec![
                (format!("{UNVERIFIED} "), Role::Warn),
                (text::esc(&n.name), Role::Warn),
                (format!("  {source} · unverified"), Role::Muted),
            ]
        };
        out.push(field(label, parts));
    }
}

fn service_lines(t: &Target, h: &Host, svc: &Service, width: usize, out: &mut Vec<DLine>) {
    let s = &t.services;
    out.push(field(
        "Port",
        vec![(
            format!(
                "{} on {}",
                text::port_proto(svc),
                text::esc(&text::host_name(h))
            ),
            Role::Text,
        )],
    ));
    let mut state = vec![(text::esc(&svc.state), state_role(&svc.state))];
    if !svc.seen_in_last_import {
        state.push((" · not in the last scan".to_owned(), Role::Warn));
    }
    out.push(field("State", state));
    if let Some(n) = text::service_name(svc) {
        let mut parts = vec![(text::esc(&n), Role::Text)];
        if text::shows_tls(svc) {
            parts.push((format!("  {TLS} TLS"), Role::Accent));
        }
        out.push(field("Service", parts));
    }
    for (label, value) in [
        ("Product", svc.product.as_deref()),
        ("Version", svc.version.as_deref()),
        ("Extra info", svc.extrainfo.as_deref()),
        ("OS type", svc.ostype.as_deref()),
    ] {
        if let Some(v) = value {
            out.push(field(label, vec![(text::esc(v), Role::Text)]));
        }
    }
    for (i, c) in svc.cpe.iter().enumerate() {
        let label = if i == 0 { "CPE" } else { "" };
        out.push(field(label, vec![(text::esc(c), Role::Muted)]));
    }
    // HTTP services link to their site-map origin.
    if let Some(url) = text::service_url(h, svc) {
        let known = text::origins(h, svc)
            .iter()
            .any(|o| t.tree.map().locate(o, "").is_some());
        out.push(field("URL", vec![(text::esc(&url), Role::Text)]));
        let mut line = more(vec![(SITE_MAP_BUTTON.to_owned(), Role::Button)]);
        if !known {
            line.spans
                .push(("  not browsed yet".to_owned(), Role::Muted));
        }
        line.button = Some(Action::Target(TargetCmd::ServicesShowInSiteMap));
        out.push(line);
    }
    out.push(field("Scope", host_scope_parts(s, h)));
    out.push(field(
        "Seen",
        vec![(
            format!(
                "{} → {}",
                text::stamp(svc.first_seen),
                text::stamp(svc.last_seen)
            ),
            Role::Text,
        )],
    ));
    if let Some(n) = s.results(svc.id).map(|r| r.urls.len()).filter(|n| *n > 0) {
        out.push(field(
            "URLs",
            vec![
                (n.to_string(), Role::Text),
                (" found by ffuf · in the URLs row".to_owned(), Role::Muted),
            ],
        ));
    }
    tls_lines(s, svc, out);
    smb_lines(s, svc, width, out);
    if !svc.scripts.is_empty() {
        out.push(DLine::blank());
        out.push(DLine::one("Scripts", Role::Head));
        script_lines(&svc.scripts, width, out);
    }
    out.push(DLine::blank());
    out.push(DLine::one("Observations", Role::Head));
    match s.observations(svc.id) {
        None => out.push(DLine::one("  Loading…", Role::Muted)),
        Some(_) if s.observations_error(svc.id).is_some() => out.push(DLine::one(
            format!(
                "  Unavailable · {}",
                text::esc(s.observations_error(svc.id).unwrap_or_default())
            ),
            Role::Warn,
        )),
        Some([]) => out.push(DLine::one("  None", Role::Muted)),
        Some(obs) => {
            for o in obs {
                let file = s
                    .import(o.import_id)
                    .map(|r| text::esc_fit(&r.file_name, 18))
                    .unwrap_or_else(|| format!("import {}", o.import_id.0));
                let what = [
                    o.name.as_deref(),
                    o.product.as_deref(),
                    o.version.as_deref(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
                out.push(DLine {
                    spans: vec![
                        (
                            format!("  {}  ", columns::pad(&file, 18, false)),
                            Role::Muted,
                        ),
                        (
                            columns::pad(&text::esc(&o.state), 9, false),
                            state_role(&o.state),
                        ),
                        (text::esc(&what), Role::Text),
                    ],
                    button: None,
                    hang: None,
                });
            }
        }
    }
}

/// Each script: its id, then its output escaped, wrapped and capped at
/// [`SCRIPT_ROWS`] rows.
fn script_lines(scripts: &[hexe_core::assets::ScriptOutput], width: usize, out: &mut Vec<DLine>) {
    let room = width.saturating_sub(4).max(4);
    for sc in scripts {
        out.push(DLine::one(format!("  {}", text::esc(&sc.id)), Role::Label));
        let rows: Vec<String> = text::esc_lines(&sc.output)
            .iter()
            .flat_map(|l| text::wrap(l, room))
            .collect();
        let total = rows.len();
        for r in rows.into_iter().take(SCRIPT_ROWS) {
            out.push(DLine::one(format!("    {r}"), Role::Text));
        }
        if total > SCRIPT_ROWS {
            out.push(DLine::one(
                format!("    … {} more rows", total - SCRIPT_ROWS),
                Role::Muted,
            ));
        }
        if sc.truncated {
            out.push(DLine::one("    Output cut at 64 KiB", Role::Muted));
        }
    }
}

/// The import history, newest first.
fn import_lines(s: &Services, width: usize, out: &mut Vec<DLine>) {
    let n = s.imports().len();
    out.push(DLine::one(
        if n == 0 {
            "Imports".to_owned()
        } else {
            format!("Imports ({n})")
        },
        Role::Head,
    ));
    if n == 0 {
        out.push(DLine::one("  None yet", Role::Muted));
        return;
    }
    for r in s.imports().iter().rev() {
        let when = r.started.unwrap_or(r.imported_at);
        out.push(DLine {
            spans: vec![
                ("  ".to_owned(), Role::Text),
                (text::esc(&r.file_name), Role::Text),
                (format!(" · {}", text::stamp(when)), Role::Muted),
            ],
            button: None,
            hang: Some(4),
        });
        // Wrapped at its indent, never cut (L1/L4 UX should-fix 4).
        out.push(DLine {
            spans: vec![(format!("    {}", text::record_counts_text(r)), Role::Muted)],
            button: None,
            hang: Some(4),
        });
        // QA-190: what the import could not represent.
        for skipped in text::record_skipped_lines(r) {
            out.push(DLine {
                spans: vec![(format!("    {skipped}"), Role::Warn)],
                button: None,
                hang: Some(4),
            });
        }
        if let Some(args) = &r.nmap_args {
            let shown = text::esc_fit(args, u16::try_from(width.saturating_sub(4)).unwrap_or(80));
            out.push(DLine::one(format!("    {shown}"), Role::Muted));
        }
    }
}

fn style_of(role: Role, theme: &Theme) -> Style {
    match role {
        Role::Head => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        Role::Label => Style::default().fg(theme.text_muted),
        Role::Text => Style::default().fg(theme.text),
        Role::Muted => theme.muted(),
        Role::Warn => Style::default().fg(theme.warn),
        Role::Ok => Style::default().fg(theme.ok),
        Role::Danger => Style::default().fg(theme.danger),
        Role::Accent => Style::default().fg(theme.accent),
        Role::Button => Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
        Role::Severity(s) => crate::tools::findings::severity_style(s, theme),
    }
}

fn render_detail(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let s = &t.services;
    let title = detail_title(s);
    let block = pane_block(&title, focused(t, SVC_DETAIL, cx), theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let content = padded(inner, theme);
    if content.height == 0 || content.width < 8 {
        return;
    }
    hits.note(index, SLOT_SVC_DETAIL, LayoutNote::Area(content));
    if s.hosts().is_empty() && s.imports().is_empty() {
        // QA-370: the view's own bindings, not a modal's (see render_tree).
        let chain = super::super::base_chain(t, SVC_DETAIL);
        let lines: Vec<Filled> = SERVICES_PANES[SVC_DETAIL]
            .empty
            .iter()
            .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect();
        empty_state(&lines, inner, frame, theme);
        return;
    }
    let lines = detail_lines(t, content.width);
    let max = lines
        .len()
        .saturating_sub(usize::from(content.height.max(1)));
    let offset = s.detail_offset.min(max);
    draw_lines(&lines, offset, content, frame, hits, theme);
}

/// Draws `lines` from `offset` into `content`, one per row, recording
/// their buttons.
pub(super) fn draw_lines(
    lines: &[DLine],
    offset: usize,
    content: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    for (k, l) in lines
        .iter()
        .skip(offset)
        .take(usize::from(content.height))
        .enumerate()
    {
        let r = Rect {
            y: content.y + u16::try_from(k).unwrap_or(0),
            height: 1,
            ..content
        };
        let mut room = usize::from(r.width);
        let mut spans = Vec::with_capacity(l.spans.len());
        let mut x = r.x;
        for (text, role) in &l.spans {
            let before = room;
            push(&mut spans, &mut room, text, style_of(*role, theme));
            let w = u16::try_from(before - room).unwrap_or(0);
            if *role == Role::Button {
                if let Some(a) = &l.button {
                    hits.push(
                        Rect::new(x, r.y, w, 1),
                        HitTarget::Button(Box::new(a.clone())),
                    );
                }
            }
            x = x.saturating_add(w);
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).alignment(Alignment::Left),
            r,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field value with no spaces (a CPE) wraps at a token delimiter
    /// (`:` or `/`), never mid-token (QA-194).
    #[test]
    fn a_cpe_wraps_at_a_delimiter_not_mid_token() {
        let line = field(
            "CPE",
            vec![("cpe:/a:openbsd:openssh:9.6p1".to_owned(), Role::Muted)],
        );
        let rows = hang_wrap(line, 24);
        assert!(rows.len() > 1, "the CPE should wrap: {rows:?}");
        // Every break but the last lands after a `:` or `/`, so no token
        // is split across rows.
        for r in rows.iter().take(rows.len() - 1) {
            let last = r.text().trim_end().chars().last().unwrap_or(' ');
            assert!(
                matches!(last, ':' | '/'),
                "row ends mid-token at {last:?}: {:?}",
                r.text()
            );
        }
    }
}
