//! Drawing the Map lens's node card (U9, `docs/ux/map.md` §7–§11): the
//! card column (context line or breadcrumb trail, titled sections, rows,
//! the request preview under them), the compact peek under 100 cells, and
//! the opened exchange hosted in the Map (G13). Pure functions of the
//! tool's state; they record hit regions and layout notes only (rule 4:
//! every value was escaped when the card landed).

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::TargetCmd;
use super::card::{
    Act, Line as CLine, Role, Seg, PREVIEW_MIN, SECTIONS_MIN, SECTIONS_PCT, SECTIONS_PCT_OPENED,
};
use super::surface_render::{card_of, CardView};
use super::{Target, SLOT_CARD_ROWS, SURF_CARD, SURF_PREVIEW};
use crate::action::{Action, ViewCmd};
use crate::hit::{HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::theme::Theme;
use crate::tools::peek::{self, Subject};
use crate::tools::proxy::columns;
use crate::tools::proxy::render::empty_state;
use crate::tools::tab::TabId;
use crate::tools::RenderCx;
use crate::ui::roles::message::Pane;

/// The card's fact label column (§7.1).
const FACT_LABEL: usize = 12;
/// The compact peek's label column (§9).
const PEEK_LABEL: usize = 9;
/// Fewest cells a card title keeps (§7.1).
const MIN_TITLE: usize = 8;

/// The `↻ reading history` hint (P6 rule 8).
pub const READING_HINT: &str = "↻ reading history";

/// The card's header view: the tree's ([`card_of`]), with a path's method
/// in the title when the path has one method (P2: `POST /api/v1/cart`, the
/// endpoint itself) and the kind `path` when it has several (its card
/// lists them under `Methods`). Read from the tree, so the title never
/// changes when the card lands.
pub(super) fn head_view(t: &Target) -> Option<CardView> {
    let mut view = card_of(t)?;
    let row = t.surface.selected_row()?;
    if let (super::surface::RowKind::Path { .. }, Some(at)) = (&row.kind, row.at.as_ref()) {
        if at.method.is_none() && !row.unseen && at.methods.trim().contains(' ') {
            view.kind = "path";
        }
    }
    // QA-EG5-5: a folder is not an endpoint.
    if super::card_ops::is_folder(row) {
        view.kind = "folder";
    }
    if let Some(m) = title_method(t) {
        view.title = format!("{m} {}", view.title);
    }
    Some(view)
}

/// The method [`head_view`] puts before a single-method path's title
/// (escaped), if any.
fn title_method(t: &Target) -> Option<String> {
    let row = t.surface.selected_row()?;
    let (super::surface::RowKind::Path { .. }, Some(at)) = (&row.kind, row.at.as_ref()) else {
        return None;
    };
    let methods = at.methods.trim();
    (at.method.is_none() && !row.unseen && !methods.is_empty() && !methods.contains(' '))
        .then(|| columns::clean(methods))
}

/// The header's title and meta (index into `variants`) when the title
/// does not fit beside the chosen meta (`entity-graph.md` P2 and P6
/// Narrow; EG5 §10 must-fix 3): the meta gives way first (fullest first:
/// `where`, then the scope word, then the hints) with the whole title
/// (`POST /api/v1/cart`); only when no meta leaves room does the method
/// go, the path alone tried against each meta again; else the whole title
/// is cut as before. `room` is the title's room beside a meta.
fn title_give_way(
    title: &str,
    method: Option<&str>,
    variants: &[String],
    chosen: usize,
    room: impl Fn(&str) -> u16,
) -> (usize, String) {
    let at = |i: usize| variants.get(i).map_or("", String::as_str);
    for i in chosen..variants.len().max(chosen + 1) {
        if columns::cells(title) <= usize::from(room(at(i))) {
            return (i, title.to_owned());
        }
    }
    let path = method
        .and_then(|m| title.strip_prefix(m))
        .and_then(|rest| rest.strip_prefix(' '))
        .filter(|p| !p.is_empty());
    if let Some(path) = path {
        for i in chosen..variants.len() {
            if columns::cells(path) <= usize::from(room(at(i))) {
                return (i, path.to_owned());
            }
        }
    }
    (chosen, columns::fit(title, room(at(chosen))))
}

/// The chain the card's key notes resolve in (the tree's, for the Run
/// key the card shares with it).
pub(super) fn card_chain() -> Vec<Context> {
    vec![
        Context::MapCard,
        Context::List,
        Context::MapTree,
        Context::Sitemap,
        Context::Services,
        Context::Target,
    ]
}

/// Where the card column's parts go (MAP-E2, `map.md` §31.4): its line,
/// the action row, the request preview, the sections at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CardParts {
    /// The context line (or the opened card's rule).
    pub head: Rect,
    /// The action row (no rows while the card is drilled in: the verbs
    /// act on the tree's selected row).
    pub bar: Rect,
    /// The section lines.
    pub list: Rect,
    /// The request preview, its rule included.
    pub preview: Option<Rect>,
}

/// True where the request preview stands over the sections (MAP-E2: from
/// 100 cells; the Tab order follows it).
pub(super) fn preview_first(t: &Target) -> bool {
    t.level.has_exchange()
}

/// The card column's parts in `rect`: the preview takes what the sections
/// leave, at least [`PREVIEW_MIN`] rows; the sections stand under it, up
/// to [`SECTIONS_PCT`] % of the body (never under [`SECTIONS_MIN`] rows
/// while they have that many lines).
pub fn card_parts(t: &Target, rect: Rect) -> CardParts {
    let head = Rect {
        height: rect.height.min(1),
        ..rect
    };
    let bar_rows = u16::from(t.card.trail.is_empty() && rect.height > 2);
    let bar = Rect {
        y: rect.y.saturating_add(head.height),
        height: bar_rows,
        ..rect
    };
    let top = head.height + bar_rows;
    let body = Rect {
        y: rect.y.saturating_add(top),
        height: rect.height.saturating_sub(top),
        ..rect
    };
    let lines = t
        .card
        .shown
        .as_ref()
        .map_or(0, |s| u16::try_from(s.lines.len()).unwrap_or(u16::MAX));
    let want_preview = t.card.subject().is_some() && t.card.shown.is_some();
    // Under 100 cells the card is opened for its facts: the sections come
    // first there, as before (§7.5), with the larger share.
    if want_preview && !preview_first(t) {
        let cap = u16::try_from(u32::from(body.height) * u32::from(SECTIONS_PCT_OPENED) / 100)
            .unwrap_or(body.height);
        let sections = lines.min(cap).max(1);
        let left = body.height.saturating_sub(sections);
        if left >= PREVIEW_MIN {
            return CardParts {
                head,
                bar,
                list: Rect {
                    height: sections,
                    ..body
                },
                preview: Some(Rect {
                    y: body.y + sections,
                    height: left,
                    ..body
                }),
            };
        }
    } else if want_preview {
        let cap = u16::try_from(u32::from(body.height) * u32::from(SECTIONS_PCT) / 100)
            .unwrap_or(body.height)
            .max(SECTIONS_MIN);
        let sections = lines.min(cap).max(1);
        let left = body.height.saturating_sub(sections);
        if left >= PREVIEW_MIN {
            return CardParts {
                head,
                bar,
                preview: Some(Rect {
                    height: left,
                    ..body
                }),
                list: Rect {
                    y: body.y + left,
                    height: sections,
                    ..body
                },
            };
        }
    }
    CardParts {
        head,
        bar,
        list: body,
        preview: None,
    }
}

/// Draws the card column in `rect` (`opened`: over the whole body under
/// 100 cells or under the rows, its line a rule).
#[allow(clippy::too_many_arguments)] // one card, its host's state
pub(super) fn render_card(
    t: &Target,
    index: TabId,
    rect: Rect,
    opened: bool,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    if rect.area() == 0 {
        return;
    }
    let theme = cx.theme;
    let focused = cx.show_focus && t.modal.is_none() && t.surface_panes.focus() == SURF_CARD;
    let Some(view) = head_view(t) else {
        let body = Rect {
            y: rect.y.saturating_add(1),
            height: rect.height.saturating_sub(1),
            ..rect
        };
        empty_state(
            &[
                "Nothing selected".to_owned(),
                "Select a host, service or path".to_owned(),
            ],
            body,
            frame,
            theme,
        );
        return;
    };
    let p = card_parts(t, rect);
    draw_head(t, index, &view, p.head, opened, frame, hits, theme);
    hits.actions_bar(p.bar, frame, cx);
    hits.note(index, SLOT_CARD_ROWS, LayoutNote::Area(p.list));
    // MAP-SRC: a share's card is its facts from the store (what its
    // service's card says stands on the service row).
    if t.share_row().is_some() && t.card.trail.is_empty() {
        let body = match p.preview {
            Some(pr) => p.list.union(pr),
            None => p.list,
        };
        super::shares_render::facts(&view.facts, body, frame, theme);
        return;
    }
    if let Some(pr) = p.preview {
        draw_preview(t, index, pr, frame, hits, cx);
    }
    draw_lines(t, index, p.list, focused, frame, hits, cx);
}

/// The card's header: the breadcrumb trail while drilled in (`‹ a › b ›
/// c`, each crumb a hit target), else the title; `kind · where · scope`
/// right (§7.1, §8), giving way where, then scope, then kind.
#[allow(clippy::too_many_arguments)]
fn draw_head(
    t: &Target,
    index: TabId,
    view: &CardView,
    rect: Rect,
    rule: bool,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    theme: &Theme,
) {
    let w = usize::from(rect.width);
    let edge = if rule { 2 } else { 1 };
    let rule_style = Style::default().fg(theme.border);
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let mut x = rect.x;
    let put = |frame: &mut Frame, x: &mut u16, text: &str, style: Style| -> Rect {
        let tw = crate::ui::width(text);
        let room = rect.right().saturating_sub(*x);
        let shown = columns::fit(text, room);
        let r = Rect::new(*x, rect.y, crate::ui::width(&shown).min(room), 1);
        frame
            .buffer_mut()
            .set_stringn(*x, rect.y, &shown, usize::from(room), style);
        *x = x.saturating_add(tw.min(room));
        r
    };
    if rule {
        let fill = "─".repeat(w);
        frame
            .buffer_mut()
            .set_stringn(rect.x, rect.y, fill, w, rule_style);
        put(frame, &mut x, "─ ", rule_style);
    } else {
        frame
            .buffer_mut()
            .set_stringn(rect.x, rect.y, " ".repeat(w), w, Style::default());
        put(frame, &mut x, " ", Style::default());
    }
    // The meta (only without a trail: a drilled node names its kind), led
    // by the live state (P6: `↻ reading history`, `N new ↓`), which gives
    // way only before the title.
    let trail = &t.card.trail;
    let hint = t.card.live.reading.then_some(READING_HINT);
    let badge = badge_text(&t.card.badge());
    let lead = |with_hint: bool| -> Vec<String> {
        [
            with_hint.then_some(hint).flatten().map(str::to_owned),
            badge.clone(),
        ]
        .into_iter()
        .flatten()
        .collect()
    };
    let join = |lead: Vec<String>, rest: String| -> String {
        let mut parts = lead;
        if !rest.is_empty() {
            parts.push(rest);
        }
        parts.join(" · ")
    };
    let mut variants: Vec<String> = if trail.is_empty() {
        meta_variants(view)
            .into_iter()
            .map(|m| join(lead(true), m))
            .collect()
    } else {
        vec![join(
            lead(true),
            trail.last().map(|c| c.kind.to_owned()).unwrap_or_default(),
        )]
    };
    variants.push(join(lead(true), String::new()));
    variants.push(join(lead(false), String::new()));
    variants.push(String::new());
    variants.dedup();
    let mut chosen = variants
        .iter()
        .position(|m| {
            m.is_empty()
                || crate::ui::width(m) as usize
                    + 2
                    + edge * 2
                    + MIN_TITLE.min(columns::cells(&view.title))
                    <= w
        })
        .unwrap_or(variants.len());
    let meta_width = |m: &str| {
        if m.is_empty() {
            0
        } else {
            crate::ui::width(m) + 2
        }
    };
    let end_for = |m: &str| {
        rect.right()
            .saturating_sub(meta_width(m) + u16::try_from(edge).unwrap_or(1))
    };
    let title = if trail.is_empty() {
        let x0 = x;
        let (i, title) = title_give_way(
            &view.title,
            title_method(t).as_deref(),
            &variants,
            chosen,
            |m| end_for(m).saturating_sub(x0).saturating_sub(1),
        );
        chosen = i;
        Some(title)
    } else {
        None
    };
    let meta = variants.get(chosen).cloned().unwrap_or_default();
    let meta_w = meta_width(&meta);
    let room_end = end_for(&meta);
    if let Some(title) = title {
        put(frame, &mut x, &title, bold);
        if rule {
            put(frame, &mut x, " ", rule_style);
        }
    } else {
        // `‹ shop.acme.test › cart › qty`: the last three titles.
        let back = put(frame, &mut x, "‹ ", Style::default().fg(theme.text_muted));
        hits.push(
            back,
            HitTarget::Button(Box::new(Action::Target(TargetCmd::MapBack))),
        );
        let mut crumbs: Vec<(usize, String)> = Vec::new();
        crumbs.push((0, view.title.clone()));
        for (i, c) in trail.iter().enumerate() {
            crumbs.push((i + 1, c.title.clone()));
        }
        let skip = crumbs.len().saturating_sub(3);
        if skip > 0 {
            put(frame, &mut x, "… › ", Style::default().fg(theme.text_muted));
        }
        let last = crumbs.len() - 1;
        for (k, (depth, title)) in crumbs.iter().enumerate().skip(skip) {
            if x >= room_end {
                break;
            }
            let style = if k == last {
                bold
            } else {
                Style::default().fg(theme.text_muted)
            };
            let room = room_end.saturating_sub(x);
            let shown = columns::fit(title, room.min(40));
            let r = put(frame, &mut x, &shown, style);
            if k != last {
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::Target(TargetCmd::MapCrumb(*depth)))),
                );
                put(frame, &mut x, " › ", Style::default().fg(theme.text_muted));
            }
        }
    }
    if !meta.is_empty() {
        let mx = rect
            .right()
            .saturating_sub(meta_w + u16::try_from(edge - 1).unwrap_or(0));
        if mx > x {
            frame.buffer_mut().set_stringn(
                mx,
                rect.y,
                format!(" {meta} "),
                usize::from(meta_w),
                theme.muted(),
            );
            // The badge is a button: it scrolls to the first new line.
            if let Some(b) = badge.as_deref() {
                if let Some(at) = meta.find(b) {
                    let bx = mx
                        .saturating_add(1)
                        .saturating_add(crate::ui::width(meta.get(..at).unwrap_or_default()));
                    let r = Rect::new(bx, rect.y, crate::ui::width(b), 1).intersection(rect);
                    hits.push(
                        r,
                        HitTarget::Row {
                            tool: index,
                            pane: SURF_CARD,
                            row: super::card::row_hit(t.card.gen, super::card_ops::BADGE_LINE),
                        },
                    );
                }
            }
        }
    }
}

/// `2 new ↓` / `1 new ↑` (P6 rule 6; `↓` wins when both).
fn badge_text(b: &crate::tools::live::Badge) -> Option<String> {
    if b.below > 0 {
        Some(format!("{} new ↓", b.below))
    } else if b.above > 0 {
        Some(format!("{} new ↑", b.above))
    } else {
        None
    }
}

/// `kind · where · scope`, fullest first.
fn meta_variants(c: &CardView) -> Vec<String> {
    let parts = |place: bool, scope: bool| -> String {
        let mut v = vec![c.kind.to_owned()];
        if place {
            if let Some(p) = &c.place {
                v.push(p.clone());
            }
        }
        if scope {
            if let Some(s) = c.scope {
                v.push(s.to_owned());
            }
        }
        v.join(" · ")
    };
    let mut out = vec![
        parts(true, true),
        parts(false, true),
        parts(false, false),
        String::new(),
    ];
    out.dedup();
    out
}

/// The section lines from the scroll offset: rules, facts, rows (the
/// selected one with `▸`; the band only while the card has focus, L6).
fn draw_lines(
    t: &Target,
    index: TabId,
    area: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if area.area() == 0 {
        return;
    }
    let card = &t.card;
    // The error state wins over an older card still on screen: the
    // standing node's card could not be read (plain words, the next step,
    // the raw reason bounded and escaped under them).
    if let Some(why) = card.error_here() {
        draw_error(why, area, frame, hits, cx);
        return;
    }
    let Some(shown) = card.shown.as_ref() else {
        empty_state(&["Loading…".to_owned()], area, frame, theme);
        return;
    };
    // The old card dims while the new one loads (§12 rule 1).
    let stale = !card.current() || card.loading();
    let chain = card_chain();
    let mut y = area.y;
    if stale {
        frame.buffer_mut().set_stringn(
            area.x + 1,
            y,
            "Loading…",
            usize::from(area.width.saturating_sub(1)),
            theme.muted(),
        );
        y += 1;
    }
    let mut i = card.offset;
    while y < area.bottom() {
        let Some(line) = shown.lines.get(i) else {
            break;
        };
        let r = Rect::new(area.x, y, area.width, 1);
        match line {
            CLine::Rule {
                title,
                count,
                crumb,
                run_hint,
            } => {
                let hint = run_hint
                    .then(|| {
                        cx.labels
                            .primary_compact(&Action::Target(TargetCmd::RunAction), &chain)
                            .map(|k| format!("{k} run ▸"))
                    })
                    .flatten();
                draw_rule(
                    title,
                    count.as_deref(),
                    crumb.as_deref(),
                    hint,
                    r,
                    frame,
                    theme,
                );
                // `region:card next` / `region:card facts`: the rule and
                // the rows under it.
                let region = if shown.next_at == Some(i) {
                    Some(crate::tutorial::anchor::Region::CardNext)
                } else if shown.facts_at == Some(i) {
                    Some(crate::tutorial::anchor::Region::CardFacts)
                } else {
                    None
                };
                if let Some(region) = region {
                    let rows = shown
                        .lines
                        .get(i + 1..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|l| !matches!(l, CLine::Rule { .. }))
                        .count();
                    let h = u16::try_from(rows + 1)
                        .unwrap_or(u16::MAX)
                        .min(area.bottom().saturating_sub(y));
                    hits.name(Rect { height: h, ..r }, region);
                }
            }
            CLine::Fact {
                label,
                value,
                warn,
                muted,
            } => {
                let lab = format!(" {label:<FACT_LABEL$}");
                let room = r
                    .width
                    .saturating_sub(u16::try_from(columns::cells(&lab)).unwrap_or(0));
                let style = if *warn {
                    Style::default().fg(theme.warn)
                } else if stale || *muted {
                    theme.muted()
                } else {
                    Style::default().fg(theme.text)
                };
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(lab, theme.muted()),
                        Span::styled(columns::fit(value, room), style),
                    ])),
                    r,
                );
                // P6: a new fact carries `+` in the marker column.
                if card.is_new(i) {
                    frame
                        .buffer_mut()
                        .set_stringn(r.x, r.y, "+", 1, Style::default().fg(theme.ok));
                }
            }
            CLine::Issue { severity, text } => {
                // Playtest I2: the severity word and the issue in the
                // severity's colour; the word reads without colour too.
                let lab = format!(" {:<FACT_LABEL$}", hexe_core::graph::TLS_ISSUE_LABEL);
                let word = format!("{} ", severity.label());
                let room = r.width.saturating_sub(
                    u16::try_from(columns::cells(&lab) + columns::cells(&word)).unwrap_or(0),
                );
                let style = if stale {
                    theme.muted()
                } else {
                    crate::tools::findings::severity_style(*severity, theme)
                };
                frame.render_widget(
                    Paragraph::new(Line::from(vec![
                        Span::styled(lab, theme.muted()),
                        Span::styled(word, style.add_modifier(Modifier::BOLD)),
                        Span::styled(columns::fit(text, room), style),
                    ])),
                    r,
                );
                if card.is_new(i) {
                    frame
                        .buffer_mut()
                        .set_stringn(r.x, r.y, "+", 1, Style::default().fg(theme.ok));
                }
            }
            CLine::Row {
                segs,
                act,
                key,
                more,
                mask,
                tail,
            } => {
                let selected = card.sel == Some(i);
                hits.push(
                    r,
                    HitTarget::Row {
                        tool: index,
                        pane: SURF_CARD,
                        row: super::card::row_hit(card.gen, i),
                    },
                );
                // The Traffic row runs exactly `map.show_in_traffic`: a
                // click on it is that action (key and mouse alike).
                if matches!(act, Act::Traffic) && !stale {
                    hits.push(
                        r,
                        HitTarget::Button(Box::new(Action::Target(TargetCmd::MapShowInTraffic))),
                    );
                }
                let revealed = mask.as_deref().is_some_and(|m| card.is_revealed(m));
                let segs = match mask.as_deref() {
                    Some(m) if revealed => &m.shown,
                    _ => segs,
                };
                // A masked row's note says how to show it (or hide it
                // again): the live chord of `map.reveal_value`, else the
                // click; the note is the click's target (QA-2253).
                let new = card.is_new(i);
                // EG5b: an empty `Tags` / `Note` row says `click to edit`
                // only while selected (spec P5b); why an edit is refused
                // (`tags unavailable`) shows always (QA-EG5b-3).
                let tail = &tail.clone().filter(|t| {
                    selected || !matches!(act, Act::Edit(_)) || t != super::card::EDIT_HINT
                });
                let note = match mask {
                    Some(_) => Some(reveal_note(revealed, cx, &chain)),
                    None => key
                        .as_ref()
                        .and_then(|a| cx.labels.primary_compact(a, &chain))
                        .or_else(|| tail.clone())
                        // P6: a selected new row says so (`▸` wins over `+`).
                        .or_else(|| (selected && new).then(|| "new".to_owned())),
                };
                if mask.is_some() && !stale {
                    if let Some(n) = &note {
                        let w = u16::try_from(columns::cells(n) + 2).unwrap_or(u16::MAX);
                        let at = Rect {
                            x: r.right().saturating_sub(w),
                            width: w.min(r.width),
                            ..r
                        };
                        hits.push(
                            at,
                            HitTarget::Button(Box::new(Action::Target(TargetCmd::MapRevealAt(
                                super::card::row_hit(card.gen, i),
                            )))),
                        );
                    }
                }
                let mut segs = relabel(t, act, segs);
                // A masked row keeps its reveal note on the right; its own
                // note (`+2 elsewhere`) follows the values instead.
                if let (Some(_), Some(tl)) = (mask, tail) {
                    segs.push(Seg {
                        text: format!("  {tl}"),
                        role: Role::Muted,
                        flex: false,
                    });
                }
                draw_row(
                    &segs,
                    note.as_deref(),
                    Marker {
                        selected,
                        new: new && !selected,
                    },
                    focused,
                    // One focus cue on screen (§10): a selected name row
                    // keeps its `▸` while the card has no focus, but its
                    // name is drawn muted, not in the name accent, which
                    // read as a second cue beside the tree's band (I2/I3
                    // UX review).
                    stale || (selected && !focused && matches!(act, Act::CertName { .. })),
                    r,
                    frame,
                    theme,
                );
                if selected {
                    // An unfolded import shows its whole command (MAP-03);
                    // a selected row its muted second line, cut.
                    let room = area.width.saturating_sub(3);
                    let under = if card.is_unfolded(i) {
                        super::card::unfold_lines(more.as_deref(), room)
                    } else {
                        more.iter().map(|m| columns::fit(m, room)).collect()
                    };
                    for m in under {
                        if y + 1 >= area.bottom() {
                            break;
                        }
                        y += 1;
                        frame.buffer_mut().set_stringn(
                            area.x + 3,
                            y,
                            m,
                            usize::from(room),
                            theme.muted(),
                        );
                    }
                }
            }
        }
        y += 1;
        i += 1;
    }
    // A3: the card's scroll bar, over its last column.
    crate::ui::kit::scrollbar::pane(
        area,
        (index, super::SURF_CARD),
        shown.lines.len() as u64,
        card.offset as u64,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// The note of a masked row: `<chord> reveal` / `<chord> hide`, or
/// `click reveals` / `click hides` while `map.reveal_value` has no chord.
fn reveal_note(revealed: bool, cx: &RenderCx, chain: &[Context]) -> String {
    let verb = if revealed { "hide" } else { "reveal" };
    match cx
        .labels
        .primary_compact(&Action::Target(TargetCmd::MapRevealValue), chain)
    {
        Some(k) => format!("{k} {verb}"),
        None => format!("click {verb}s"),
    }
}

/// The card's error state (U9 fix round): what happened in plain words,
/// the next step (`{nav.confirm}` or a click tries again; the whole area
/// is the click's target), then the raw reason, escaped and cut to
/// [`super::card::ERROR_CHARS`].
fn draw_error(
    why: &str,
    area: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let key = cx
        .labels
        .primary_compact(&Action::Confirm, &card_chain())
        .map_or_else(|| "Click".to_owned(), |k| format!("{k} or click"));
    // One line: escaped, cut to the pane (and to ERROR_CHARS) with `…`.
    let reason: String = columns::clean(why)
        .chars()
        .take(super::card::ERROR_CHARS)
        .collect();
    let reason = columns::fit(&reason, area.width.saturating_sub(2));
    empty_state(
        &[
            "This card could not be read".to_owned(),
            format!("{key} to try again"),
            reason,
        ],
        area,
        frame,
        cx.theme,
    );
    hits.push(
        area,
        HitTarget::Button(Box::new(Action::Target(TargetCmd::MapCardRetry))),
    );
}

/// A Send/Scan row names the request it acts on: the previewed one
/// (selected, else the newest), the row's id rewritten to it.
fn relabel(t: &Target, act: &Act, segs: &[Seg]) -> Vec<Seg> {
    let (Act::Run(p), Some(subject)) = (act, t.card.subject()) else {
        return segs.to_vec();
    };
    use hexe_core::graph::PivotAction as P;
    let old = match p.action {
        P::SendToRecast(id) | P::SendToRitual(id) | P::SendToScry(id) | P::RevealInsertion(id) => {
            id
        }
        _ => return segs.to_vec(),
    };
    if old == subject {
        return segs.to_vec();
    }
    segs.iter()
        .map(|s| Seg {
            text: s
                .text
                .replace(&format!("#{}", old.0), &format!("#{}", subject.0)),
            ..s.clone()
        })
        .collect()
}

/// A section rule `─ Title N · crumb ─────── r run ▸ ─` (L5: `border`,
/// title `text`, count `text_muted`; never focus).
fn draw_rule(
    title: &str,
    count: Option<&str>,
    crumb: Option<&str>,
    hint: Option<String>,
    r: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let w = usize::from(r.width);
    let border = Style::default().fg(theme.border);
    let mut spans = vec![Span::styled("─ ", border)];
    let mut used = 2;
    spans.push(Span::styled(
        title.to_owned(),
        Style::default().fg(theme.text),
    ));
    used += columns::cells(title);
    if let Some(c) = count {
        let t = format!(" {c}");
        used += columns::cells(&t);
        spans.push(Span::styled(t, theme.muted()));
    }
    if let Some(c) = crumb {
        let t = format!(" · {c}");
        used += columns::cells(&t);
        spans.push(Span::styled(t, theme.muted()));
    }
    spans.push(Span::styled(" ", border));
    used += 1;
    let hint = hint
        .map(|h| format!(" · {h} "))
        .filter(|h| used + columns::cells(h) + 3 <= w);
    let tail = hint.as_ref().map_or(0, |h| columns::cells(h)) + 1;
    let fill = w.saturating_sub(used + tail);
    spans.push(Span::styled("─".repeat(fill), border));
    if let Some(h) = hint {
        spans.push(Span::styled(h, theme.muted()));
    }
    spans.push(Span::styled("─", border));
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
}

/// What a row's marker column shows.
#[derive(Debug, Clone, Copy)]
struct Marker {
    /// `▸`.
    selected: bool,
    /// `+` in `ok` (P6: new since the user last looked; `▸` wins).
    new: bool,
}

/// One selectable row: `▸` (or `+`), its segments, the key note
/// right-aligned.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    segs: &[Seg],
    note: Option<&str>,
    m: Marker,
    focused: bool,
    stale: bool,
    r: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let selected = m.selected;
    let band = selected && focused;
    let base = if band {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, band);
    let marker = if selected && focused {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    let w = usize::from(r.width);
    let note_w = note.map_or(0, |n| columns::cells(n) + 2);
    // QA-EG5-15: the note's two extra cells trail it, so on their own they
    // leave no gap before the note when the content fills the row; the room
    // gives up two more so a gap always shows (the content cuts with `…`
    // first).
    let gap = if note.is_some() { 2 } else { 0 };
    let room = w.saturating_sub(2 + note_w + gap);
    let mut spans = vec![if selected {
        Span::styled("▸ ", marker)
    } else if m.new {
        Span::styled("+ ", Style::default().fg(theme.ok))
    } else {
        Span::styled("  ", marker)
    }];
    let mut used = 0usize;
    // A flexible segment (a finding's title) gives way first, so what
    // follows it (`F-n  evidence #id`) keeps its cells.
    let total: usize = segs.iter().map(|s| columns::cells(&s.text)).sum();
    let over = total.saturating_sub(room);
    for s in segs {
        if used >= room {
            break;
        }
        let mut cap = room - used;
        if s.flex && over > 0 {
            cap = cap.min(columns::cells(&s.text).saturating_sub(over).max(MIN_TITLE));
        }
        let text = columns::fit(&s.text, u16::try_from(cap).unwrap_or(0));
        used += columns::cells(&text);
        let style = match s.role {
            _ if stale => tint(theme.text_muted),
            Role::Text => base,
            Role::Bold => base.add_modifier(Modifier::BOLD),
            Role::Muted => tint(if band {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
            Role::Warn => tint(theme.warn),
            Role::Disabled => tint(theme.text_disabled),
            Role::Name => {
                let st = theme.syntax.http_query_name;
                if band {
                    base.patch(st).bg(theme.selection)
                } else {
                    st
                }
            }
            Role::Value => {
                let st = theme.syntax.http_query_value;
                if band {
                    base.patch(st).bg(theme.selection)
                } else {
                    st
                }
            }
            Role::Sev(sv) => {
                let st = crate::tools::findings::severity_style(sv, theme);
                if band {
                    base.patch(st)
                } else {
                    st
                }
            }
            Role::Status(code) => {
                let st = crate::tools::proxy::render::status_style(Some(code), theme);
                if band {
                    base.patch(st)
                } else {
                    st
                }
            }
        };
        spans.push(Span::styled(text, style));
    }
    let pad = w.saturating_sub(2 + used + note_w);
    spans.push(Span::styled(" ".repeat(pad), base));
    if let Some(n) = note {
        spans.push(Span::styled(
            format!("{n}  "),
            tint(if band {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
}

/// Cells of the preview from which its rule lists every view (`brief raw
/// decoded hex`); under it `brief raw`, so the response's meta stays.
const PREVIEW_SWITCH_MIN: u16 = 72;

/// The request preview under the sections (§7.5): Traffic's peek
/// component, read-only; its rule is the exchange header (L18).
fn draw_preview(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && t.modal.is_none() && t.surface_panes.focus() == SURF_PREVIEW;
    hits.push(
        rect,
        HitTarget::Pane {
            tool: index,
            pane: SURF_PREVIEW,
        },
    );
    let subject = t.card.subject();
    // The old record stays while the next loads.
    let shown = subject
        .and_then(|id| t.card.loaded_for(id))
        .or(t.card.loaded.as_ref());
    let mut peek = t.card.peek.clone();
    peek.focused = focused;
    // One switch for both messages: the role's views, `brief` the glance.
    let glance = peek.view == peek::PeekView::Brief;
    let live = subject.and_then(|id| t.card.loaded_for(id));
    let raw = |p: &Pane| p.view() == peek::MsgView::Raw && !p.decoded();
    let request = live.map(|l| &l.request);
    let response = live.and_then(|l| l.response.as_ref());
    if live.is_some() {
        let hex = request.is_some_and(|p| p.view() == peek::MsgView::Hex);
        let decoded = response.is_some_and(Pane::decoded);
        let pretty = request.is_some_and(Pane::pretty);
        peek.switch = vec![
            (ViewCmd::Brief, glance || request.is_some_and(Pane::brief)),
            (ViewCmd::Raw, !glance && request.is_none_or(raw) && !decoded),
        ];
        // A narrow card keeps the response's size and time on the rule:
        // the further views are listed once one of them shows (their keys
        // and the role's nodes work all the same).
        if rect.width >= PREVIEW_SWITCH_MIN || (!glance && (hex || decoded || pretty)) {
            if response.is_some() {
                peek.switch.push((ViewCmd::Decoded, !glance && decoded));
            }
            peek.switch.push((ViewCmd::Pretty, !glance && pretty));
            peek.switch.push((ViewCmd::Hex, !glance && hex));
        }
    }
    let empty: Vec<String> = match (subject, &t.card.load_error) {
        (Some(id), Some((e, why))) if *e == id => {
            vec![format!("Cannot show #{}", id.0), columns::clean(why)]
        }
        (Some(id), _) => vec![format!("Loading #{}…", id.0)],
        (None, _) => vec!["No request here".to_owned()],
    };
    if let Some(l) = t.card.preview_panes() {
        draw_preview_panes(&peek, l, index, rect, frame, hits, cx);
        return;
    }
    let fold = hexe_core::http::brief::FoldList::default();
    peek::render(
        &peek,
        shown.map(|l| Subject {
            summary: &l.record.summary,
            request: l.request.editor(),
            response: l.response.as_ref().map(Pane::editor),
            now: cx.now,
        }),
        &empty,
        &fold,
        index,
        rect,
        frame,
        hits,
        theme,
    );
}

/// The preview out of its glance: the peek's rule and parts, each message
/// drawn by the message role (its caret and selection, every view).
fn draw_preview_panes(
    peek: &peek::Peek,
    l: &super::card::Loaded,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if rect.height < 2 || rect.width < 8 {
        return;
    }
    let content = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    let parts = peek::parts(content, [usize::MAX / 4; 2]);
    let pad = |r: Rect| Rect {
        x: r.x.saturating_add(1),
        width: r
            .width
            .saturating_sub(if peek::side_by_side(content.width) {
                1
            } else {
                2
            }),
        ..r
    };
    let response = l.response.as_ref();
    let line1_shown = response.is_none_or(|r| r.editor().at_top()) && parts.response.height > 0;
    peek::draw_rule(
        peek,
        Subject {
            summary: &l.record.summary,
            request: l.request.editor(),
            response: response.map(Pane::editor),
            now: cx.now,
        },
        line1_shown,
        rect,
        frame,
        hits,
        theme,
    );
    for (pane, part, p) in [
        (super::EX_REQUEST, parts.request, Some(&l.request)),
        (super::EX_RESPONSE, parts.response, response),
    ] {
        hits.push(part, HitTarget::Pane { tool: index, pane });
        match p {
            Some(p) => {
                if let Some(v) = hits.message_body(pane, p, pad(part), frame, theme) {
                    hits.note(index, pane, LayoutNote::Editor(v));
                }
            }
            None => peek::no_response(&l.record.summary, pad(part), frame, theme),
        }
    }
    peek::draw_dividers(&parts, frame, theme);
}

/// The compact peek under the tree (§9, mock 12): the card's line as its
/// rule, then each section as a 9-cell label column with its first entry,
/// `Next` flowed on one line (`! intrusive` kept).
pub(super) fn render_compact(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    if rect.height < 2 {
        return;
    }
    let Some(view) = head_view(t) else { return };
    draw_head(
        t,
        index,
        &view,
        Rect { height: 1, ..rect },
        true,
        frame,
        hits,
        theme,
    );
    let body = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    hits.push(
        body,
        HitTarget::Pane {
            tool: index,
            pane: SURF_CARD,
        },
    );
    if let Some(why) = t.card.error_here() {
        draw_error(why, body, frame, hits, cx);
        return;
    }
    let Some(shown) = t.card.shown.as_ref().filter(|_| t.card.current()) else {
        empty_state(&["Loading…".to_owned()], body, frame, theme);
        return;
    };
    let rows = compact_rows(shown);
    let chain = card_chain();
    for (k, (label, value)) in rows.iter().enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        if k >= body.height {
            break;
        }
        let lab = format!("  {label:<PEEK_LABEL$} ");
        let room = body
            .width
            .saturating_sub(u16::try_from(columns::cells(&lab)).unwrap_or(0));
        let value = value.replace(
            "{run}",
            &cx.labels
                .primary_compact(&Action::Target(TargetCmd::RunAction), &chain)
                .unwrap_or_default(),
        );
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(lab, theme.muted()),
                Span::styled(columns::fit(&value, room), Style::default().fg(theme.text)),
            ])),
            Rect::new(body.x, body.y + k, body.width, 1),
        );
        // UX-03-04: a click on a peek row selects the card line it shows
        // (so `Enter open` opens that row, not the card's first).
        if let Some(line) = compact_line(shown, label) {
            hits.push(
                Rect::new(body.x, body.y + k, body.width, 1),
                HitTarget::Row {
                    tool: index,
                    pane: SURF_CARD,
                    row: super::card::row_hit(t.card.gen, line),
                },
            );
        }
    }
}

/// UX-03-04: the card line a compact peek row (`label`) stands for: the
/// first selectable line of its section (`Creds` is Credentials), or the
/// fact of that label.
fn compact_line(shown: &super::card::Shown, label: &str) -> Option<usize> {
    let section = match label {
        "Creds" => "Credentials",
        l => l,
    };
    let mut in_section = "";
    for (i, l) in shown.lines.iter().enumerate() {
        match l {
            CLine::Rule { title, .. } => in_section = title,
            CLine::Fact { label: f, .. } if *f == label && l.selectable() => return Some(i),
            CLine::Row { .. } if in_section == section && l.selectable() => return Some(i),
            _ => {}
        }
    }
    None
}

/// The compact peek's rows: Facts first (Product, SMB, …), then one row
/// per section with its first entry and `+N`, then Next on one line;
/// Findings and Next move up for an endpoint (§9).
pub(super) fn compact_rows(shown: &super::card::Shown) -> Vec<(String, String)> {
    let mut facts: Vec<(String, String)> = Vec::new();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut next: Vec<String> = Vec::new();
    let mut section = "";
    for l in &shown.lines {
        match l {
            CLine::Rule { title, .. } => section = title,
            // A continuation row (a second name, tech item, note line)
            // stays in the whole card; the peek keeps the first.
            CLine::Fact { label: "", .. } => {}
            CLine::Fact { label, value, .. } => facts.push(((*label).to_owned(), value.clone())),
            CLine::Issue { severity, text } => facts.push((
                hexe_core::graph::TLS_ISSUE_LABEL.to_owned(),
                format!("{} {text}", severity.label()),
            )),
            CLine::Row { segs, act, .. } => {
                let text: String = segs.iter().map(|s| s.text.as_str()).collect();
                if section == "Next" {
                    next.push(next_flow_text(segs));
                } else if matches!(act, Act::Names { .. }) {
                    // The fold row is no name; the names it stands for
                    // still count in the peek's `+N`.
                    if let Some((_, v)) = groups.iter_mut().find(|(l, _)| l == section) {
                        v.extend(shown.names_folded.iter().map(|_| String::new()));
                    }
                } else if !matches!(act, Act::MoreRequests | Act::MoreFindings) {
                    let label = match section {
                        "Credentials" => "Creds",
                        s => s,
                    };
                    match groups.iter_mut().find(|(l, _)| l == label) {
                        Some((_, v)) => v.push(text),
                        None => groups.push((label.to_owned(), vec![text])),
                    }
                }
            }
        }
    }
    let endpoint = !shown.requests.is_empty();
    if endpoint {
        // Findings first for an endpoint.
        groups.sort_by_key(|(l, _)| l != "Findings");
    }
    let mut out = Vec::new();
    let push_next = |out: &mut Vec<(String, String)>| {
        if !next.is_empty() {
            out.push(("Next".to_owned(), next.join(" · ")));
        }
    };
    if endpoint {
        push_next(&mut out);
    }
    out.extend(facts);
    for (label, v) in groups {
        let first = v.first().cloned().unwrap_or_default();
        let value = if v.len() > 1 {
            format!("{first}  +{}", v.len() - 1)
        } else {
            first
        };
        out.push((label, value));
    }
    if !endpoint {
        push_next(&mut out);
    }
    out
}

/// One Next row as the peek flows it: an intrusive action's `!` sits
/// right after the action's own name (`nxc: spray ! intrusive · on 445`),
/// never after its service, so in ` · `-joined text it cannot read as the
/// next row's (U9 fix round).
fn next_flow_text(segs: &[Seg]) -> String {
    let warn = segs.iter().position(|s| s.role == Role::Warn);
    let Some(w) = warn else {
        return segs.iter().map(|s| s.text.as_str()).collect();
    };
    let label = segs.first().map_or("", |s| s.text.as_str());
    let mark = segs.get(w).map_or("", |s| s.text.trim());
    let rest: String = segs
        .iter()
        .enumerate()
        .filter(|(k, _)| *k != 0 && *k != w)
        .map(|(_, s)| s.text.as_str())
        .collect();
    match label.split_once(" · ") {
        Some((name, place)) => format!("{name} {mark} · {place}{rest}"),
        None => format!("{label} {mark}{rest}"),
    }
}

/// The opened exchange hosted in the Map (§7.5, G13): request │ response
/// 50/50 over the whole body (stacked below 80 cells); `Esc` goes back to
/// the same tree row, card row and preview.
pub(super) fn render_exchange(
    t: &Target,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    hits.note(
        index,
        crate::shell::levels::EXCHANGE_SLOT,
        LayoutNote::Area(Rect { height: 1, ..area }),
    );
    let body = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    let Some(l) = t.card.subject().and_then(|id| t.card.loaded_for(id)) else {
        empty_state(&["Loading the request…".to_owned()], body, frame, theme);
        return;
    };
    let cols = body.width >= 80;
    let (req, resp) = if cols {
        let left = body.width / 2;
        (
            Rect {
                width: left,
                ..body
            },
            Rect {
                x: body.x + left + 1,
                width: body.width.saturating_sub(left + 1),
                ..body
            },
        )
    } else {
        let top = body.height / 2;
        (
            Rect {
                height: top,
                ..body
            },
            Rect {
                y: body.y + top,
                height: body.height - top,
                ..body
            },
        )
    };
    if cols {
        crate::shell::draw_separator(frame.buffer_mut(), req, resp, theme);
    }
    hits.name(req, crate::tutorial::anchor::Region::Request);
    hits.name(resp, crate::tutorial::anchor::Region::Response);
    for (k, (rect, ed)) in [(req, Some(&l.request)), (resp, l.response.as_ref())]
        .into_iter()
        .enumerate()
    {
        let focused = cx.show_focus && t.card.exchange_pane == k;
        hits.push(
            rect,
            HitTarget::Pane {
                tool: index,
                pane: if k == 0 {
                    super::EX_REQUEST
                } else {
                    super::EX_RESPONSE
                },
            },
        );
        let rec = &l.record;
        let titles = if k == 0 {
            // The bottom bar says the size (F5: one owner).
            peek::rule_titles("Request", None, None, None)
        } else {
            let status = ed
                .map(Pane::editor)
                .filter(|e| !e.at_top())
                .and_then(|e| peek::status_of(&rec.summary, Some(e)));
            match rec.response.as_ref() {
                // The bottom bar says the size and time (F5: one owner).
                Some(_) => peek::rule_titles("Response", status, None, None),
                None => vec!["Response".to_owned()],
            }
        };
        let inner =
            peek::message_rule(&titles, &[], focused, false, None, rect, frame, hits, theme);
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        match ed {
            // The message role draws it: the view switch in the rule, the
            // bytes with the caret.
            Some(ed) => {
                let pane = if k == 0 {
                    super::EX_REQUEST
                } else {
                    super::EX_RESPONSE
                };
                if let Some(v) = hits.message(pane, ed, rect, content, frame, theme) {
                    hits.note(index, pane, LayoutNote::Editor(v));
                }
            }
            None => empty_state(
                &["Only the request was recorded".to_owned()],
                content,
                frame,
                theme,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// QA-EG5-15: when the content fills the row, a gap still shows before
    /// the note — the note's own cells trail it, so the room gives up two
    /// more and the content cuts with `…` first; the note never butts
    /// against the text (`…on this hostclick reveals`).
    #[test]
    fn a_full_row_keeps_a_gap_before_its_note() {
        let theme = Theme::default();
        let draw = |w: u16, content: &str, note: Option<&str>| -> String {
            let mut term = Terminal::new(TestBackend::new(w, 1)).expect("terminal");
            term.draw(|f| {
                draw_row(
                    &[Seg {
                        text: content.to_owned(),
                        role: Role::Text,
                        flex: false,
                    }],
                    note,
                    Marker {
                        selected: false,
                        new: false,
                    },
                    false,
                    false,
                    f.area(),
                    f,
                    &theme,
                );
            })
            .expect("draw");
            let buf = term.backend().buffer();
            (0..w).map(|x| buf[(x, 0)].symbol()).collect()
        };
        // The content exactly fills the room the note leaves: before the
        // fix the note butted against it with no gap.
        let line = draw(
            40,
            "sid ••• (10) in 17 requests on this host",
            Some("click reveals"),
        );
        assert!(
            line.contains("  click reveals"),
            "no gap before the note: {line:?}"
        );
        assert!(
            !line.contains("hostclick"),
            "the note butts the text: {line:?}"
        );
        // A short row keeps its note right-aligned as before.
        let short = draw(40, "sid ••• (10)", Some("click reveals"));
        assert!(short.ends_with("click reveals  "), "{short:?}");
        // No note: the content keeps the whole row (38 cells after the
        // marker) as before.
        let plain = draw(40, "sid ••• (10) in 17 requests on this ho", None);
        assert!(plain.ends_with("on this ho"), "{plain:?}");
    }
}
