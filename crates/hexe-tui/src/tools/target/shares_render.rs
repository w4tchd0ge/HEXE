//! Map sources (MAP-SRC): drawing the file browser (`docs/ux/map.md`
//! §32.2). The path, the chips and the verbs are toolbars and the listing
//! a table, each drawn by its role from the frame's tree
//! ([`super::shares_nodes`]); the parent column and the details are laid
//! out here.
//!
//! ```text
//!  ← services  fs01 › Finance$ › Backups            Re-list  Find ^F  Download…
//!  all  changed 4  interesting 7  not opened 64        as CORP\svc_backup · read
//!  Finance$      │     Name                 Size      Modified │ finance-vault.kdbx
//!  Backups\      │ ~   2026\             4 items  21 Dec 02:00 │ Size     38.2 KiB
//!  Invoices\     │ +◆  ERP_2026-12-21.bak 4.5 GiB 21 Dec 02:00 │ Kind     ◆ creds
//!  5 of 6                 listed 21 Dec 14:40 by nxc · from the store, no request
//! ```

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::shares::{Body, Browser, Cue, Flag, SHARE_LIST, SHARE_PARENT};
use super::shares_nodes as sn;
use super::{Target, SLOT_SHARE_ROWS, SURF_TREE};
use crate::action::{Action, TargetCmd};
use crate::hit::{HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::proxy::columns::{cells, fit};
use crate::tools::tab::TabId;
use crate::tools::RenderCx;
use crate::ui::roles::table::{Align, ColumnLook, Look, Scroll, Tone};
use crate::ui::roles::toolbar::{Hint, Hints, Weight};
use crate::ui::roles::Part;

/// From this width the parent column shows.
const PARENT_FROM: u16 = 110;
/// From this width the details column shows.
const DETAILS_FROM: u16 = 64;
/// From this listing width the `Modified` column shows.
const MODIFIED_FROM: u16 = 58;
/// From this height the rows get air between them.
const TALL: u16 = 30;
/// From this details width the labels show.
const LABELS_FROM: u16 = 36;
/// The details' label column.
const LABEL_W: u16 = 11;

/// Where the browser's parts go in the body (the area under the app's
/// context line).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Parts {
    pub path: Rect,
    pub verbs: Rect,
    pub chips: Rect,
    pub parent: Option<Rect>,
    pub list: Rect,
    pub details: Option<Rect>,
    pub footer: Rect,
}

/// The parts for `body`; `verbs_w`: the cells the verbs need, `path_w`
/// the path's.
pub(super) fn parts(body: Rect, path_w: u16, verbs_w: u16) -> Parts {
    let tall = body.height >= TALL;
    let row = |y: u16| Rect {
        y: body.y.saturating_add(y).min(body.bottom()),
        height: u16::from(y < body.height),
        ..body
    };
    let mut y = 0u16;
    let path = row(y);
    y += 1;
    // The verbs stand right of the path while both fit, else under it.
    let beside = path_w.saturating_add(verbs_w).saturating_add(4) <= body.width;
    let verbs = if beside {
        path
    } else {
        y += 1;
        row(y - 1)
    };
    if tall {
        y += 1;
    }
    let chips = row(y);
    y += 1;
    if tall {
        y += 1;
    }
    let footer = row(body.height.saturating_sub(1));
    let cols = Rect {
        y: body.y.saturating_add(y).min(body.bottom()),
        height: body.height.saturating_sub(y).saturating_sub(1),
        ..body
    };
    let parent_w = if body.width >= PARENT_FROM {
        (body.width / 7).clamp(16, 24)
    } else {
        0
    };
    let details_w = if body.width >= DETAILS_FROM {
        (body.width * 3 / 10).clamp(22, 52)
    } else {
        0
    };
    let mut x = cols.x;
    let parent = (parent_w > 0).then(|| {
        let r = Rect {
            x: x.saturating_add(1),
            width: parent_w,
            ..cols
        };
        x = r.right().saturating_add(1);
        r
    });
    let details = (details_w > 0).then(|| Rect {
        x: cols.right().saturating_sub(details_w),
        width: details_w,
        ..cols
    });
    let list_end = details.map_or(cols.right(), |d| d.x.saturating_sub(1));
    let list = Rect {
        x,
        width: list_end.saturating_sub(x),
        ..cols
    };
    Parts {
        path,
        verbs,
        chips,
        parent,
        list,
        details,
        footer,
    }
}

fn cue_style(cue: Cue, theme: &Theme) -> Style {
    match cue {
        Cue::Plain => Style::default().fg(theme.text),
        Cue::Quiet => theme.muted(),
        Cue::Warn => Style::default().fg(theme.warn),
        Cue::Busy => Style::default().fg(theme.accent),
        Cue::Good => Style::default().fg(theme.ok),
    }
}

/// `text` in lines of at most `width` cells: at spaces, or (`path`) after
/// `\` and `/`; a piece longer than a line is cut where the line ends.
pub(super) fn wrap(text: &str, width: usize, path: bool) -> Vec<String> {
    if width == 0 {
        return Vec::new();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut w = 0usize;
    // The pieces a line may end after.
    let mut pieces: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        cur.push(c);
        let end = if path {
            c == '\\' || c == '/' || c == ' '
        } else {
            c == ' '
        };
        if end {
            pieces.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        pieces.push(cur);
    }
    for piece in pieces {
        let pw = cells(piece.trim_end_matches(' '));
        if w > 0 && w + pw > width {
            lines.push(line.trim_end_matches(' ').to_owned());
            line = String::new();
            w = 0;
        }
        for c in piece.chars() {
            let cw = cells(c.encode_utf8(&mut [0; 4]));
            if w + cw > width {
                if c == ' ' {
                    continue;
                }
                lines.push(line.trim_end_matches(' ').to_owned());
                line = String::new();
                w = 0;
            }
            line.push(c);
            w += cw;
        }
    }
    if !line.trim_end_matches(' ').is_empty() {
        lines.push(line.trim_end_matches(' ').to_owned());
    }
    lines
}

/// The key of `action` in the browser's chain, compact.
fn key_of(t: &Target, action: &Action, cx: &RenderCx) -> Option<String> {
    cx.labels
        .primary_compact(action, &t.surface_chain(SURF_TREE))
}

fn share(c: super::actions::ShareCmd) -> Action {
    Action::Target(TargetCmd::Share(c))
}

/// The hints of a toolbar's children and the cells its widest form takes.
fn bar_hints(
    hits: &super::nodes::Placer<'_>,
    bar: &'static str,
    mut hint: impl FnMut(&crate::tree::Node, usize) -> Hint,
) -> (Hints, u16) {
    let tree = hits.tree();
    let mut hints = Hints::new();
    let mut used = 1u16;
    if let Some(node) = tree.get(sn::id(bar)) {
        for (i, n) in tree.children(node).iter().enumerate() {
            let h = hint(n, i);
            let text = h.text.clone().unwrap_or_else(|| n.label.text.clone());
            used = used
                .saturating_add(crate::ui::width(&text))
                .saturating_add(crate::ui::roles::toolbar::GAP);
            hints.insert(n.id, h);
        }
    }
    (hints, used)
}

/// Draws the file browser in `area` (row 0 is the app's context line).
pub(super) fn render(
    t: &Target,
    br: &Browser,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut super::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    use super::actions::ShareCmd;
    let theme = cx.theme;
    let body = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    if body.height < 4 || body.width < 20 {
        return;
    }
    hits.push(
        body,
        HitTarget::Pane {
            tool: index,
            pane: SURF_TREE,
        },
    );
    hits.name(body, crate::tutorial::anchor::Region::Map);
    let plain = !theme.glyphs.minimap();

    // ---- the toolbars' texts ------------------------------------------
    let (path_hints, path_w) = bar_hints(hits, sn::PATH, |n, i| {
        let key = match &n.key {
            hexe_core::tree::NodeKey::Slot(k) => k.as_ref(),
            _ => "",
        };
        let last = n.state.contains(hexe_core::tree::NodeState::EXPANDED);
        match key {
            "back" => Hint {
                weight: Weight::Flat,
                drop: None,
                text: Some(if plain {
                    "< services".to_owned()
                } else {
                    "← services".to_owned()
                }),
                ..Hint::default()
            },
            "host" => Hint {
                drop: Some(1),
                ..Hint::default()
            },
            _ => Hint {
                weight: Weight::Flat,
                // The folders in the middle give way first, from the top.
                drop: if last || i <= 2 {
                    None
                } else {
                    Some(u8::try_from(i).unwrap_or(u8::MAX).saturating_add(2))
                },
                text: Some(format!(
                    "{} {}",
                    if plain { ">" } else { "›" },
                    fit(&n.label.text, 28)
                )),
                ..Hint::default()
            },
        }
    });
    let (verb_hints, verbs_w) = bar_hints(hits, sn::VERBS, |n, _| {
        let (action, rank) = match n.label.text.as_str() {
            "Re-list" => (share(ShareCmd::Relist), 30),
            "Find" => (Action::Find(crate::action::FindCmd::Open), 20),
            "Download…" => (share(ShareCmd::Download), 40),
            _ => (share(ShareCmd::CopyPath), 10),
        };
        let label = &n.label.text;
        Hint {
            weight: Weight::Quiet,
            drop: Some(rank),
            right: true,
            text: Some(match key_of(t, &action, cx) {
                Some(k) => format!("{label} {k}"),
                None => label.clone(),
            }),
            shorter: vec![(rank.saturating_add(5), label.clone())],
            ..Hint::default()
        }
    });
    let (chip_hints, _) = bar_hints(hits, sn::SHOW, |n, _| {
        if n.role == hexe_core::tree::Role::Label {
            return Hint {
                right: true,
                drop: Some(1),
                ..Hint::default()
            };
        }
        let count = n.value.as_ref().map(|v| v.text.as_str());
        Hint {
            weight: Weight::Flat,
            drop: None,
            text: Some(match count {
                Some(c) => format!("{} {c}", n.label.text),
                None => n.label.text.clone(),
            }),
            ..Hint::default()
        }
    });

    let p = parts(body, path_w, verbs_w);
    let path_rect = if p.verbs == p.path {
        Rect {
            width: p.path.width.saturating_sub(verbs_w),
            ..p.path
        }
    } else {
        p.path
    };
    hits.toolbar(sn::id(sn::PATH), &path_hints, path_rect, frame, theme);
    let verbs_rect = if p.verbs == p.path {
        Rect {
            x: path_rect.right(),
            width: p.path.width.saturating_sub(path_rect.width),
            ..p.path
        }
    } else {
        p.verbs
    };
    hits.toolbar(sn::id(sn::VERBS), &verb_hints, verbs_rect, frame, theme);
    hits.toolbar(sn::id(sn::SHOW), &chip_hints, p.chips, frame, theme);

    // ---- the columns ---------------------------------------------------
    let rule = Style::default().fg(theme.border);
    let bar_at = |x: u16, frame: &mut Frame| {
        for y in p.list.y..p.list.bottom() {
            frame.buffer_mut().set_string(x, y, "│", rule);
        }
    };
    if let Some(parent) = p.parent {
        draw_parent(br, index, parent, frame, hits, theme);
        bar_at(parent.right(), frame);
    }
    if let Some(details) = p.details {
        bar_at(details.x.saturating_sub(1), frame);
        let inner = Rect {
            x: details.x.saturating_add(1),
            width: details.width.saturating_sub(2),
            ..details
        };
        hits.place(details, sn::id(sn::DETAILS), Part::Body);
        draw_details(br, inner, frame, theme);
    }
    draw_listing(t, br, index, p.list, frame, hits, cx);

    // ---- the footer ----------------------------------------------------
    let (mut left, right, cue) = br.footer();
    if p.list.width < MODIFIED_FROM {
        // No room for the column: the selected entry's time stands here.
        if let Some(m) = br
            .shown(br.sel)
            .map(|s| s.modified)
            .filter(|m| !m.is_empty())
        {
            left = format!("{left}   modified {}", m.trim());
        }
    }
    let w = usize::from(p.footer.width);
    let left = format!(" {left}");
    let room = w.saturating_sub(cells(&left) + 3);
    let right = fit(&right, u16::try_from(room).unwrap_or(0));
    let gap = w.saturating_sub(cells(&left) + cells(&right) + 1);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(left, theme.muted()),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, cue_style(cue, theme)),
        ])),
        p.footer,
    );
}

fn draw_parent(
    br: &Browser,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut super::nodes::Placer<'_>,
    theme: &Theme,
) {
    hits.place(rect, sn::id(sn::BESIDE), Part::Body);
    let rows = sn::beside_rows(br);
    let h = usize::from(rect.height);
    let cur = rows.iter().position(|r| r.2).unwrap_or(0);
    // The shown folder stays in sight.
    let first = if rows.len() <= h {
        0
    } else {
        cur.saturating_sub(h / 2).min(rows.len() - h)
    };
    for (k, (name, dir, current)) in rows.iter().enumerate().skip(first).take(h) {
        let Ok(dy) = u16::try_from(k - first) else {
            break;
        };
        let r = Rect {
            y: rect.y + dy,
            height: 1,
            ..rect
        };
        let mut text = name.clone();
        if *dir && !br.path.is_empty() {
            text.push(br.kind().separator());
        }
        let style = if *current {
            Style::default()
                .fg(theme.text)
                .bg(theme.surface_raised)
                .add_modifier(Modifier::BOLD)
        } else if *dir {
            Style::default().fg(theme.text)
        } else {
            theme.muted()
        };
        let text = crate::tools::proxy::columns::pad(&text, r.width, false);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        if *dir {
            hits.push(
                r,
                HitTarget::Row {
                    tool: index,
                    pane: SHARE_PARENT,
                    row: u64::try_from(k).unwrap_or(u64::MAX),
                },
            );
        }
    }
}

fn draw_details(br: &Browser, rect: Rect, frame: &mut Frame, theme: &Theme) {
    if rect.width < 8 || rect.height == 0 {
        return;
    }
    let (title, details) = br.details();
    let labels = rect.width >= LABELS_FROM;
    let value_w = usize::from(if labels {
        rect.width.saturating_sub(LABEL_W + 1)
    } else {
        rect.width
    });
    let mut lines: Vec<Line<'static>> = Vec::new();
    for t in wrap(&title, usize::from(rect.width), true) {
        lines.push(Line::styled(
            t,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::default());
    for d in details {
        // The path stands apart, under the facts.
        if matches!(d.label, "UNC" | "URL") {
            lines.push(Line::default());
        }
        let wrapped = wrap(&d.value, value_w, d.path);
        for (i, text) in wrapped.into_iter().enumerate() {
            let mut spans = Vec::new();
            if labels {
                let label = if i == 0 { d.label } else { "" };
                spans.push(Span::styled(
                    crate::tools::proxy::columns::pad(label, LABEL_W + 1, false),
                    theme.muted(),
                ));
            }
            spans.push(Span::styled(text, cue_style(d.cue, theme)));
            lines.push(Line::from(spans));
        }
    }
    frame.render_widget(Paragraph::new(lines), rect);
}

/// A share row's card: its facts, values wrapping under themselves.
pub(super) fn facts(
    facts: &[(&'static str, String, bool)],
    rect: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let rect = Rect {
        x: rect.x.saturating_add(1),
        width: rect.width.saturating_sub(2),
        ..rect
    };
    if rect.width < 12 {
        return;
    }
    let labels = rect.width >= LABELS_FROM;
    let value_w = usize::from(if labels {
        rect.width.saturating_sub(LABEL_W + 1)
    } else {
        rect.width
    });
    let mut lines: Vec<Line<'static>> = vec![Line::default()];
    for (label, value, warn) in facts {
        let unc = matches!(*label, "UNC" | "URL");
        if unc {
            lines.push(Line::default());
        }
        for (i, text) in wrap(value, value_w, unc).into_iter().enumerate() {
            let mut spans = Vec::new();
            if labels {
                spans.push(Span::styled(
                    crate::tools::proxy::columns::pad(
                        if i == 0 { label } else { "" },
                        LABEL_W + 1,
                        false,
                    ),
                    theme.muted(),
                ));
            }
            let style = if *warn {
                Style::default().fg(theme.warn)
            } else if unc {
                theme.muted()
            } else {
                Style::default().fg(theme.text)
            };
            spans.push(Span::styled(text, style));
            lines.push(Line::from(spans));
        }
    }
    frame.render_widget(Paragraph::new(lines), rect);
}

fn draw_listing(
    t: &Target,
    br: &Browser,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut super::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    use super::actions::ShareCmd;
    let theme = cx.theme;
    let plain = !theme.glyphs.minimap();
    let rect = Rect {
        x: rect.x.saturating_add(1),
        width: rect.width.saturating_sub(2),
        ..rect
    };
    let id = sn::table_id(t);
    let (size_w, mod_w) = (10u16, 12u16);
    let with_modified = rect.width >= MODIFIED_FROM;
    let fixed = 2 + 1 + 1 + size_w + 1 + if with_modified { mod_w + 1 } else { 0 } + 1;
    let name_w = rect.width.saturating_sub(fixed).max(6);
    let mut columns = vec![
        ColumnLook {
            width: 1,
            align: Align::Left,
            heading: Some(""),
            tone: Tone::Text,
        },
        ColumnLook::new(name_w, Align::Left),
        ColumnLook::new(size_w, Align::Right),
    ];
    if with_modified {
        columns.push(ColumnLook::new(mod_w, Align::Right));
    }
    let key = |a: Action, or: &str| key_of(t, &a, cx).unwrap_or_else(|| or.to_owned());
    let empty = match br.body() {
        Body::Rows => None,
        Body::Listing => Some(vec![
            format!("{} Listing…", br.spinner()),
            "One request for this folder. Nothing else is read.".to_owned(),
        ]),
        Body::Denied(why) => Some(vec![
            "Access denied".to_owned(),
            why,
            format!(
                "As {} · another account may read it: {} asks again",
                crate::tools::proxy::columns::clean(&br.account_label),
                key(share(ShareCmd::Relist), "Re-list")
            ),
        ]),
        Body::Unlisted => Some(vec![
            "Not listed yet".to_owned(),
            format!(
                "{} lists this folder: one request, after you confirm it",
                key(share(ShareCmd::Relist), "Re-list")
            ),
        ]),
        Body::Empty => Some(vec![
            "Empty folder".to_owned(),
            "The last listing reported nothing in it".to_owned(),
        ]),
        Body::NoHits => Some(match br.chip {
            super::actions::ShareChip::Find if br.find_text.trim().is_empty() => vec![
                "Find a name".to_owned(),
                "Type a part of a file or folder name · every listed share is searched".to_owned(),
                "From the store: no request is sent".to_owned(),
            ],
            super::actions::ShareChip::Find => vec![
                "No name matches".to_owned(),
                "Only folders somebody listed are known".to_owned(),
            ],
            _ => vec![
                format!("Nothing {} here", br.chip.word()),
                format!("{} back to the folder", key(Action::Cancel, "Esc")),
            ],
        }),
    };
    let mut look = Look {
        lead: 2,
        columns,
        owner: Some((index, SHARE_LIST)),
        scroll: Scroll::Bar,
        empty,
        ..Look::default()
    };
    // Tones and fitted texts, per drawn row.
    {
        let tree = hits.tree();
        if let Some(table) = tree.get(id) {
            let first = table
                .count
                .map_or(0, |c| usize::try_from(c.first_shown).unwrap_or(0));
            for (k, row) in crate::ui::roles::table::rows(tree, table).enumerate() {
                let Some(shown) = br.shown(first + k) else {
                    continue;
                };
                if let Some(c) = shown.mark {
                    use hexe_core::rtree::Change;
                    let (glyph, colour) = match c {
                        Change::New => ("+", theme.ok),
                        Change::Gone => (if plain { "-" } else { "−" }, theme.danger),
                        Change::Changed => ("~", theme.warn),
                    };
                    look.marks.insert(row.id, (glyph, colour));
                }
                let cells = tree.children(row);
                let cell = |i: usize| cells.get(i).map(|c| c.id);
                if let Some(c) = cell(0) {
                    let (text, tone) = match shown.flag {
                        Flag::None => ("", Tone::Text),
                        Flag::Interest => (
                            if plain { "!" } else { "◆" },
                            Tone::Colour(Some(theme.warn)),
                        ),
                        Flag::Downloaded => {
                            (if plain { "v" } else { "↓" }, Tone::Colour(Some(theme.ok)))
                        }
                    };
                    look.texts.insert(c, text.to_owned());
                    look.tones.insert(c, tone);
                }
                if shown.gone {
                    for i in 1..4 {
                        if let Some(c) = cell(i) {
                            look.tones.insert(c, Tone::Gone);
                        }
                    }
                    continue;
                }
                if let Some(c) = cell(1) {
                    if shown.dir {
                        look.tones.insert(c, Tone::Status(Some(theme.info)));
                    }
                }
                if let Some(c) = cell(2) {
                    look.tones.insert(
                        c,
                        match shown.size_cue {
                            Cue::Plain => Tone::Text,
                            Cue::Quiet => Tone::Muted,
                            Cue::Warn => Tone::Colour(Some(theme.warn)),
                            Cue::Busy => Tone::Colour(Some(theme.accent)),
                            Cue::Good => Tone::Colour(Some(theme.ok)),
                        },
                    );
                }
                if let Some(c) = cell(3) {
                    look.tones.insert(c, Tone::Muted);
                }
            }
        }
    }
    if let Some(rows) = hits.table(id, &look, rect, frame, theme) {
        hits.note(index, SLOT_SHARE_ROWS, LayoutNote::Area(rows));
    }
}
