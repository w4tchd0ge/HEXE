//! Recast's frame model (ST2, `docs/arch/semantic-tree.md` §10): the one
//! place a Recast frame reads Recast's state. It builds the tree
//! ([`super::tree`]), lays it out ([`Layout`], rects by node) and derives
//! what the draw needs beside the nodes, keyed by them: layout hints
//! ([`Look`]: title forms, cues, fitted texts, the keys they name) and
//! paint payloads ([`Paint`]: the editors, the Render view, line inputs).
//! [`super::render`] draws from a [`Model`] alone; nothing there reads
//! [`Recast`], a tab or its UI state.

use hexe_core::http::HttpMessage;
use hexe_core::recast::RecastTab;
use hexe_core::tree::NodeId;
use ratatui::layout::{Constraint, Layout as Split, Rect};
use ratatui::text::Line;

use super::render::{
    settings_layout, SettingsFit, MAX_TAB_TITLE, QUERY_HINT, SENDING_GLYPH, SETTINGS_BOUNDARY,
};
use super::tree::{Ids, RecastTree, TreeCx};
use super::{
    bytes_label, display_text, strip_titles, time_label, Recast, TabUi, REQUEST, RESPONSE,
};
use crate::action::{Action, InsertionCmd};
use crate::keymap::Context;
use crate::tools::cast_settings::render::PaneView;
use crate::tools::{border, fill_marked, RenderCx, ToolView};
use crate::tree::{Tree, TreeBuilder};
use crate::ui::roles::context::{Hints as ContextHints, TargetHint};
use crate::ui::roles::form::Form;
use crate::ui::roles::message::pair;
use crate::ui::roles::toolbar::Hints;
use crate::ui::roles::{Paint, PaintItem};

/// One Recast frame: the tree, its side tables and its layout.
pub(crate) struct Model<'a> {
    /// The tree.
    pub tree: Tree,
    /// Every node action and the [`Action`] it runs.
    pub resolve: Vec<(NodeId, hexe_core::tree::ActionName, Action)>,
    /// The cast bar's layout hints.
    pub hints: Hints,
    /// The ids the draw looks nodes up by.
    pub ids: Ids,
    /// Paint payloads.
    pub paint: Paint<'a>,
    /// Rects.
    pub layout: Layout,
    /// Layout hints of the panes, notices and dialogs.
    pub look: Look<'a>,
}

/// Where each part goes (Recast's layout, `recast.md` §C.1).
#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    /// One message is shown at a time (P14): the switch in its rule.
    pub one: Option<hexe_core::tree::NodeId>,
    /// The cast bar's row.
    pub bar: Rect,
    /// Everything under the bar.
    pub rest: Rect,
    /// The `From the browser` row (BX5; empty without one).
    pub browser: Rect,
    /// The template notice's row (empty without one).
    pub notice: Rect,
    /// The message panes' area.
    pub panes: Rect,
    /// The request and response panes.
    pub rects: Vec<Rect>,
    /// The Cast Settings pane, when open and placed.
    pub settings: Option<Rect>,
    /// The columns drawn (their separators follow them).
    pub columns: Vec<Rect>,
    /// The resizable gutters (boundary index, rect).
    pub gutters: Vec<(usize, Rect)>,
    /// The request | response divider, when the `PaneSet` has one.
    pub divider: Option<Rect>,
    /// Cast Settings covers the response (a deck).
    pub covers: bool,
}

/// What the panes, notices and dialogs show beyond their nodes' text.
#[derive(Default)]
pub(crate) struct Look<'a> {
    /// The keymap chain of Recast's focus (the empty state's keys).
    pub chain: Vec<Context>,
    /// The template notice.
    pub template: Option<TemplateLook<'a>>,
    /// The request pane.
    pub request: Option<RequestLook<'a>>,
    /// The response pane.
    pub response: Option<ResponseLook>,
    /// The keymap chain of the response pane (the Render view's keys).
    pub response_chain: Vec<Context>,
    /// What the panes' bottom bars say, `[request, response]`.
    pub bars: [crate::ui::roles::message::find::Meta; 2],
    /// The in-flight status on the response's rule: its text and whether
    /// the Raw | Render chips take room.
    pub sending: Option<(String, bool)>,
    /// The Cast Settings pane.
    pub settings: Option<SettingsLook>,
    /// The live label of the key that adds the picked operation in
    /// Transmute… (`Enter`).
    pub enter: String,
    /// The group dialog's layout (QA-2777), with its node.
    pub group: Option<(NodeId, Form)>,
    /// Cast Settings' dialog's layout (QA-2777), with its node.
    pub settings_dialog: Option<(NodeId, Form)>,
}

/// The template notice's texts.
pub(crate) struct TemplateLook<'a> {
    /// The template (its notice is fitted to the row).
    pub template: &'a super::template::TabTemplate,
    /// The editor no longer holds the template's bytes.
    pub diverged: bool,
    /// ` Ctrl+E change ` when the picker has something to offer.
    pub key: Option<String>,
}

/// The request pane's rule and status line.
pub(crate) struct RequestLook<'a> {
    /// Title forms, widest first.
    pub titles: Vec<String>,
    /// The note forms when the attempt went out as other bytes than shown.
    pub sent: Option<Vec<String>>,
    /// Their short tag for a narrow rule.
    pub tag: Option<&'static str>,
    /// The caveat forms (rule and status line).
    pub caveats: Vec<String>,
    /// The status line's forms when they differ from the rule's.
    pub status_forms: Option<Vec<String>>,
    /// The length cue's held form (the switch's name).
    pub hold: Option<Vec<String>>,
    /// The status line's cue is advice (what to do about a withheld name).
    pub advice: bool,
    /// The length cue (or the note for recorded names) goes on the rule.
    pub length_note: bool,
    /// The brief view's fold list and scroll, when it is shown.
    pub brief: Option<(&'a hexe_core::http::brief::FoldList, usize)>,
    /// The withheld note's forms (a click on them opens Variables…).
    pub withheld: Option<Vec<String>>,
    /// The note for names that came with the request (a click on it makes
    /// one a variable).
    pub plain: Option<Vec<String>>,
    /// That note is the one on the rule.
    pub plain_note: bool,
}

/// The response pane: the lens rule over a settled response, else the
/// pane with its status title and empty states.
pub(crate) enum ResponseLook {
    /// A settled response.
    Lens {
        /// Title forms, widest first.
        titles: Vec<String>,
        /// The status code painted on the rule, when shown.
        code: Option<u16>,
        /// The Render view is shown.
        rendering: bool,
        /// E6: the decoded view is on (the switch keeps `decoded` first).
        decoded: bool,
    },
    /// Sending, failed, not sent or no response yet.
    Pane {
        /// A group cast never reached this member.
        not_sent: bool,
        /// The Raw | Render chips follow the title.
        chips: bool,
        /// A response is shown under the title.
        shown: bool,
        /// Scry's anchor A badge.
        anchored: bool,
        /// The status on the title.
        status: StatusLook,
        /// The Render view is shown.
        rendering: bool,
        /// The send's error.
        error: Option<String>,
        /// The empty state.
        empty: Empty,
    },
}

/// The response title's status (fitted when drawn).
pub(crate) enum StatusLook {
    /// Nothing.
    None,
    /// `↻ Sending · Esc cancels`.
    Sending(String),
    /// `✗ Failed · 12 ms`.
    Failed {
        /// `✗ Failed` or `✗ Timed out`.
        what: &'static str,
        /// The elapsed time.
        time: String,
    },
    /// `200 OK · 1,234 B · 87 ms · 2 redirects`.
    Done {
        /// The status code.
        code: Option<u16>,
        /// ` OK`.
        reason: String,
        /// Size, `truncated`, time.
        parts: Vec<String>,
        /// `2 redirects`.
        redirects: Option<String>,
    },
}

/// The response pane's empty state.
pub(crate) enum Empty {
    /// Cancelling a send.
    Cancelling,
    /// Sending (its cancel hint).
    Sending(Line<'static>),
    /// A group cast never reached this member, and why.
    NotSent(String),
    /// The send failed.
    Failed(String),
    /// A draft over `n` attempts.
    Edited(usize),
    /// No response yet.
    Nothing,
}

/// The Cast Settings pane.
pub(crate) struct SettingsLook {
    /// Its view, rows, cursor and scroll.
    pub pane: PaneView,
    /// The live key that shows the response again while the pane covers it.
    pub covers: Option<String>,
}

/// The tree context of `r` this frame.
fn tree_cx<'k>(r: &Recast, cx: &RenderCx, points_key: Option<&'k str>, one: bool) -> TreeCx<'k> {
    TreeCx {
        one,
        show_focus: cx.show_focus,
        scope_enforced: cx.scope_enforced,
        points_key,
        page: r.page_shown(cx),
        rail: cx.side_page,
    }
}

/// The insertion key Cast Settings names.
fn points_key(r: &Recast, cx: &RenderCx) -> Option<String> {
    cx.labels.compact_preferring(
        &Action::Insertion(InsertionCmd::Toggle),
        &r.pane_chain(REQUEST),
        None,
    )
}

/// The model of a Recast frame drawn into `area`.
pub(crate) fn build<'a>(r: &'a Recast, area: Rect, cx: &RenderCx) -> Model<'a> {
    let points = points_key(r, cx);
    // The panes' area: under the action row and the tab's notice rows
    // (L7: where its request came from; BX5: HEXE's browser).
    let [_, rest] = Split::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let [bar, rest] = Split::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(rest);
    let notices = r.active_ui().map_or([0, 0], |(_, ui)| {
        [
            u16::from(ui.browser.is_some()),
            u16::from(ui.template.is_some()),
        ]
    });
    let [from_row, notice_row, panes] = Split::vertical([
        Constraint::Length(notices[0]),
        Constraint::Length(notices[1]),
        Constraint::Fill(1),
    ])
    .areas(rest);
    let one = r.layout.one_in(panes);
    let RecastTree {
        spec,
        resolve,
        hints,
        ids,
    } = super::tree::build(r, &tree_cx(r, cx, points.as_deref(), one));
    let tree = TreeBuilder::new().build(spec);
    let mut paint = Paint::new();
    let mut look = Look {
        chain: r.focus_chain(),
        response_chain: r.pane_chain(RESPONSE),
        enter: cx
            .labels
            .primary_compact(&Action::Confirm, &r.focus_chain())
            .unwrap_or_else(|| "Enter".to_owned()),
        ..Look::default()
    };
    if let (
        Some(id),
        Some(super::Modal::Rename { input, .. } | super::Modal::Method { input, .. }),
    ) = (ids.dialog_field, &r.modal)
    {
        paint.put(id, PaintItem::Input(input));
    }
    if let Some(d) = &r.group_dialog {
        let problem = super::group::dialog_problem(d, &r.set);
        let form = super::group::form::layout(
            d,
            problem.as_ref(),
            &super::group::items_hint(cx),
            ids.place,
            area,
        );
        let id = ids
            .place
            .child(&hexe_core::tree::NodeKey::slot(super::group::form::KEY));
        super::group::form::paint(d, ids.place, &mut paint);
        look.group = Some((id, form));
    }
    if let Some(d) = r.settings.boxed_dialog() {
        use crate::tools::cast_settings::form;
        let id = ids.place.child(&hexe_core::tree::NodeKey::slot(form::KEY));
        form::paint(d, ids.place, &mut paint);
        look.settings_dialog = Some((id, form::layout(d, ids.place, area, &look.enter)));
    }
    let mut layout = Layout {
        bar,
        rest,
        ..Layout::default()
    };
    let Some((tab, ui)) = r.active_ui() else {
        return Model {
            tree,
            resolve,
            hints,
            ids,
            paint,
            layout,
            look,
        };
    };
    if let Some([req, resp]) = ids.panes {
        paint.put(req, PaintItem::Editor(&ui.request));
        paint.put(resp, PaintItem::Editor(&ui.response));
        // The bottom bars' find state, on their `SearchBox` nodes.
        let bar = crate::ui::roles::message::find::bar_key();
        paint.put(req.child(&bar), PaintItem::Find(&r.find[REQUEST]));
        paint.put(resp.child(&bar), PaintItem::Find(&r.find[RESPONSE]));
        look.bars = [r.bar_meta(tab, ui, REQUEST), r.bar_meta(tab, ui, RESPONSE)];
        if r.render.enabled() {
            paint.put(
                resp.child(&hexe_core::tree::NodeKey::slot("view")),
                PaintItem::Render(&r.render),
            );
        }
    }
    layout.one = ids.split.filter(|_| one).map(|s| s.child(&pair::key()));
    layout.browser = from_row;
    layout.notice = notice_row;
    layout.panes = panes;
    if let Some(t) = &ui.template {
        // QA-218: the row only claims the template while the editor still
        // holds exactly its bytes; an edit (or `Ctrl+Z` undoing the template
        // application) diverges and the row says so.
        let (_, offer) = super::template::notice_text(t);
        let key = offer
            .then(|| {
                cx.labels
                    .compact_preferring(&Action::RecastTemplateChange, &r.pane_chain(REQUEST), None)
                    .map(|k| format!(" {k} change "))
            })
            .flatten();
        look.template = Some(TemplateLook {
            template: t,
            diverged: !t.matches(ui.request.message().as_bytes()),
            key,
        });
    }
    let geo = cx.theme.shell.geometry();
    let mut rects = r.panes.rects_in(panes, geo);
    if one {
        // P14: the one shown takes the whole area.
        let shown = r.message_shown();
        for (i, rect) in rects.iter_mut().enumerate() {
            *rect = if i == shown {
                panes
            } else {
                Rect::new(panes.x, panes.y, 0, 0)
            };
        }
    }
    // Q4: Cast Settings under the response, a third column once the Recast
    // area holds three 60-cell columns.
    let subject = super::settings::subject_of(&r.set, &r.tabs, &r.panes, r.render.rendering());
    let settings_rows = r.settings.open.then(|| {
        let view = r.settings.view(&subject);
        let rows = r.settings.rows(view, &subject, points.as_deref(), None);
        (view, rows)
    });
    // P14: under the one message shown, whichever it is.
    let under_request = one && r.message_shown() == REQUEST;
    if under_request {
        rects.swap(REQUEST, RESPONSE);
    }
    let mut place = match &settings_rows {
        Some((_, rows)) => settings_layout(
            &mut rects,
            panes,
            SettingsFit {
                focused: r.settings.focused,
                stacked: one || r.panes.stacked_at(panes),
                pct: r.settings_split.value(),
                want: u16::try_from(rows.len())
                    .unwrap_or(u16::MAX)
                    .saturating_add(1),
            },
            geo,
        ),
        None => super::render::SettingsPlace {
            rect: None,
            columns: rects.clone(),
            gutter: None,
            covers: false,
        },
    };
    if under_request {
        rects.swap(REQUEST, RESPONSE);
        place.columns.swap(REQUEST, RESPONSE);
    }
    // PL: as a third column (fixed thirds) the request │ response split is
    // not the `PaneSet`'s, so it records no gutter.
    let mut gutters = if one || place.columns.len() == 3 {
        Vec::new()
    } else {
        r.panes.gutters_in(panes, geo)
    };
    layout.divider = gutters.first().map(|(_, g)| *g);
    if let Some(g) = place.gutter {
        gutters.push((SETTINGS_BOUNDARY, g));
    }
    layout.rects = rects;
    layout.settings = place.rect;
    layout.columns = place.columns;
    layout.gutters = gutters;
    layout.covers = place.covers;
    if let (Some((view, rows)), Some(_)) = (settings_rows, place.rect) {
        // A short slot: the pane covers the response while it has focus,
        // and its rule says how to get it back (§C.1).
        let covers = place
            .covers
            .then(|| {
                cx.labels
                    .primary_compact(&Action::FocusNext, &r.focus_chain())
            })
            .flatten();
        let focused = ids
            .settings
            .and_then(|id| tree.get(id))
            .is_some_and(|n| n.state.contains(hexe_core::tree::NodeState::FOCUSED));
        let cursor = r.settings.cursor_row(&rows).filter(|_| focused);
        look.settings = Some(SettingsLook {
            pane: PaneView {
                view,
                rows,
                cursor,
                scroll: r.settings.scroll,
            },
            covers,
        });
    }
    // The key the length caveat names: with the fix on cast on (B7, the
    // default) the switch that keeps the length as written, else the key
    // that fixes it now.
    let fix = cx.labels.compact_preferring(
        if tab.options().update_content_length {
            &Action::RecastAutoContentLength
        } else {
            &Action::FixContentLength
        },
        &r.pane_chain(REQUEST),
        None,
    );
    look.request = Some(request_look(r, tab, ui, fix.as_deref()));
    look.response = Some(response_look(r, tab, ui, cx));
    if tab.is_sending() {
        look.sending = Some((sending_label(r, cx), chips_shown(r, tab)));
    }
    Model {
        tree,
        resolve,
        hints,
        ids,
        paint,
        layout,
        look,
    }
}

/// The request pane's look (U4, QA-2452, QA-2759, QA-2908).
fn request_look<'a>(
    r: &'a Recast,
    tab: &RecastTab,
    ui: &TabUi,
    fix: Option<&str>,
) -> RequestLook<'a> {
    let auto = tab.options().update_content_length;
    // Scry: the attempt shown is anchor A. The size is the bottom bar's
    // (F5: one owner).
    let a = if r.shows_anchor(tab) { " · A" } else { "" };
    let mut titles = vec![format!("Request{a}")];
    // B7: the fix on cast is the default; the rule marks a tab that has it
    // switched off.
    if !auto {
        titles.insert(0, format!("Request{a} · length as written"));
    }
    titles.push("Request".to_owned());
    titles.dedup();
    let plain = super::vars::plain_caveats(&ui.plain);
    let sent = sent_caveats(tab, plain.as_deref());
    let mut advice = false;
    let mut hold = None;
    let mut status_forms = None;
    let caveats = if let Some(sent) = sent.clone() {
        // QA-2431: the rule is half the width, so what to do about a
        // `{{name}}` left as typed is said in the status line (the focused
        // editor's caveat), widest form that fits; the rule's forms follow.
        let mut detail = tab
            .shown_item()
            .map(|i| withheld_detail(&i.withheld, i.withheld_why))
            .unwrap_or_default();
        advice = !detail.is_empty();
        detail.extend(sent);
        detail
    } else {
        // Q3: the caret on a `{{name}}` the cast cannot fill says why first.
        let var = super::vars::caret_caveats(&ui.vars, ui.request.cursor());
        if var.is_empty() {
            let m = super::shown_mismatch(ui.request.message());
            hold = m
                .as_ref()
                .filter(|_| auto)
                .map(|m| border::length_hold(m, fix));
            let forms = m
                .map(|m| border::length_caveats(&m, auto, fix))
                .unwrap_or_default();
            // The status line keeps every form: the held ones name the
            // switch, and below them the bare numbers stay whole (QA-2908).
            status_forms = Some(forms.clone());
            forms
                .into_iter()
                // QA-2759: on the rule the cue keeps `on cast` in its
                // shortest form (`Length 3 → 17 on cast`, not `Length 3→17`).
                .filter(|f| !auto || f.contains("on cast") || f.contains("keeps it"))
                .collect()
        } else {
            var
        }
    };
    // The names that came with the request, when nothing else is said.
    let own = plain.clone().filter(|_| caveats.is_empty());
    let own_note = own.is_some();
    let (caveats, status_forms) = match own {
        Some(forms) => (forms, None),
        None => (caveats, status_forms),
    };
    // QA-2759: the length cue on the request's own rule, focused or not,
    // naming the switch that keeps the length as written where it fits.
    let length_note = own_note
        || sent.is_none()
            && super::vars::caret_caveats(&ui.vars, ui.request.cursor()).is_empty()
            && super::shown_mismatch(ui.request.message()).is_some();
    let withheld = tab
        .shown_item()
        .filter(|i| !i.withheld.is_empty())
        .map(|i| {
            let mut needles = withheld_caveats(&i.withheld, i.withheld_why).unwrap_or_default();
            needles.push("vars not filled".to_owned());
            needles.push("not filled".to_owned());
            needles
        });
    RequestLook {
        titles,
        tag: sent.as_ref().and_then(|_| sent_tag(tab)),
        sent,
        caveats,
        status_forms,
        hold,
        advice,
        length_note,
        brief: r.brief_shown().then(|| (r.fold(), r.req_scroll())),
        withheld,
        plain: plain.map(|mut forms| {
            forms.push(PLAIN_TAG.to_owned());
            forms
        }),
        plain_note: own_note,
    }
}

/// True when the response pane shows a settled response (not sending, not
/// failed): the lens rule then carries bytes meta only (U4).
fn response_settled(tab: &RecastTab) -> bool {
    !tab.is_sending()
        && tab.response().is_some()
        && !tab.shown_item().is_some_and(|i| i.error.is_some())
}

/// Q3: true when the response pane shows the `Not sent` state (the last
/// group cast never reached this member) instead of any response.
fn not_sent_shown(tab: &RecastTab, ui: &TabUi) -> bool {
    ui.not_sent.is_some() && !tab.is_sending()
}

/// Whether the Raw | Render chips (R2) follow the response title: there is
/// a response and rendering is on.
fn chips_shown(r: &Recast, tab: &RecastTab) -> bool {
    r.render.enabled() && tab.response().is_some()
}

/// `↻ Sending · Esc cancels` with the live cancel key, or `↻ Cancelling…`
/// once the user cancelled and the engine has not confirmed yet.
fn sending_label(r: &Recast, cx: &RenderCx) -> String {
    if r.active_ui().is_some_and(|(_, ui)| ui.cancelling) {
        return format!(" {SENDING_GLYPH} Cancelling… ");
    }
    let key = cx
        .labels
        .primary_full(&Action::Cancel, &r.pane_chain(RESPONSE))
        .unwrap_or_else(|| "Esc".to_owned());
    format!(" {SENDING_GLYPH} Sending · {key} cancels ")
}

/// ` OK` from the status line (empty when there is none or it holds
/// control characters; long phrases are cut).
fn reason(resp: &HttpMessage) -> String {
    resp.status_line()
        .and_then(|s| s.reason)
        .map(|span| resp.span_text(span).into_owned())
        .filter(|s| !s.trim().is_empty() && s.chars().all(|c| !c.is_control()))
        .map(|s| format!(" {}", display_text(&s, 24)))
        .unwrap_or_default()
}

/// The response's size as the rule says it: the real size of a body
/// `recast.json` kept only the head of (QA-2324).
fn response_size(r: &Recast, tab: &RecastTab, resp: &HttpMessage) -> String {
    let not_kept = r.not_kept_note(tab);
    bytes_label(not_kept.as_ref().map_or(resp.len(), |(n, _)| {
        usize::try_from(*n).unwrap_or(usize::MAX)
    }))
}

/// The response pane's look.
fn response_look(r: &Recast, tab: &RecastTab, ui: &TabUi, cx: &RenderCx) -> ResponseLook {
    let item = tab.shown_item();
    let truncated = item.is_some_and(|i| {
        i.redirects
            .last()
            .map_or(i.response_truncated, |h| h.response_truncated)
    });
    let redirects = item.map(|i| i.redirects.len()).filter(|n| *n > 0).map(|n| {
        let s = if n == 1 { "" } else { "s" };
        format!("{n} redirect{s}")
    });
    if response_settled(tab) && !not_sent_shown(tab, ui) {
        if let Some(resp) = tab.response() {
            let plain = cx.theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
            return lens_look(r, tab, ui, resp, truncated, redirects, plain);
        }
    }
    let not_sent = not_sent_shown(tab, ui);
    let chips = chips_shown(r, tab) && !not_sent;
    let status = if not_sent {
        StatusLook::None
    } else if tab.is_sending() {
        StatusLook::Sending(sending_label(r, cx))
    } else if let Some(item) = item.filter(|i| i.error.is_some()) {
        StatusLook::Failed {
            what: if item.timed_out {
                "✗ Timed out"
            } else {
                "✗ Failed"
            },
            time: time_label(item.elapsed),
        }
    } else if let Some(resp) = tab.response() {
        // The parts after the status, most important first; a narrow title
        // drops whole parts from the end (UX R2 request 4), never cuts one.
        let mut parts = vec![response_size(r, tab, resp)];
        if truncated {
            parts.push("truncated".to_owned());
        }
        if let Some(item) = item {
            parts.push(time_label(item.elapsed));
        }
        StatusLook::Done {
            code: resp.status_code(),
            reason: reason(resp),
            parts,
            redirects: redirects.filter(|_| item.is_some()),
        }
    } else {
        StatusLook::None
    };
    let error = item.and_then(|i| i.error.clone());
    let theme = cx.theme;
    let empty = if tab.is_sending() && ui.cancelling {
        Empty::Cancelling
    } else if tab.is_sending() {
        let chain = r.pane_chain(RESPONSE);
        Empty::Sending(
            fill_marked("{nav.cancel} cancels", &chain, &cx.labels, &cx.values)
                .line(theme.muted(), theme),
        )
    } else if let Some(why) = ui.not_sent.clone() {
        Empty::NotSent(why)
    } else if let Some(err) = error.clone() {
        Empty::Failed(err)
    } else if tab.has_draft() && !tab.history().is_empty() {
        Empty::Edited(tab.history().len())
    } else {
        Empty::Nothing
    };
    ResponseLook::Pane {
        not_sent,
        chips,
        shown: tab.response().is_some() && !not_sent,
        anchored: !not_sent && r.shows_anchor(tab),
        status,
        rendering: r.render.rendering(),
        error,
        empty,
    }
}

/// Lens shell (U4, shell.md L18): the response rule reads `Response · 97 B
/// · 87 ms` (`truncated` and `N redirects` kept); the status joins it only
/// in the `render` view or while line 1 is scrolled off.
fn lens_look(
    r: &Recast,
    tab: &RecastTab,
    ui: &TabUi,
    resp: &HttpMessage,
    truncated: bool,
    redirects: Option<String>,
    plain: bool,
) -> ResponseLook {
    let chips = chips_shown(r, tab);
    let rendering = chips && r.render.rendering();
    let show_status = rendering || !ui.response.at_top();
    let item = tab.shown_item();
    let code = resp.status_code().filter(|_| show_status);
    let reason = reason(resp);
    let status_full = code.map(|c| format!("{c}{reason}"));
    // Scry: the response shown is anchor A (kept in every narrowing).
    let head = if r.shows_anchor(tab) {
        "Response · A"
    } else {
        "Response"
    };
    // P-DE-8: the pretty view is marked before anything else.
    let head = crate::tools::peek::pretty_name(head, (!rendering).then_some(&ui.response));
    let head = head.as_str();
    let join = |parts: Vec<Option<String>>| -> String {
        std::iter::once(Some(head.to_owned()))
            .chain(parts)
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let trunc = truncated.then(|| "truncated".to_owned());
    let code_only = code.map(|c| c.to_string());
    // The size and time are the bottom bar's (F5: one owner); the Render
    // view has no bar, so there the rule keeps them.
    let size = rendering.then(|| response_size(r, tab, resp));
    let time = item.filter(|_| rendering).map(|i| time_label(i.elapsed));
    let mut titles = vec![
        join(vec![
            status_full.clone(),
            size.clone(),
            trunc.clone(),
            time.clone(),
            redirects,
        ]),
        join(vec![status_full.clone(), size.clone(), trunc.clone(), time]),
        join(vec![status_full.clone(), size.clone(), trunc]),
        join(vec![status_full.clone(), size]),
        join(vec![status_full]),
        join(vec![code_only]),
    ];
    titles.dedup();
    // E6: while the viewer shows decoded bytes the rule says so, before any
    // of the numbers (they are the wire's): each form of the name with the
    // numbers that still fit, the name alone before the next shorter name.
    let decoded_label = ui.decoded.label(tab.response()).filter(|_| !rendering);
    if decoded_label.is_some() {
        let names = crate::tools::decoded::names(head, decoded_label, plain);
        titles = names
            .iter()
            .flat_map(|name| {
                titles
                    .iter()
                    .map(|t| t.replacen(head, name, 1))
                    .chain(std::iter::once(name.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        titles.dedup();
    }
    ResponseLook::Lens {
        titles,
        code,
        rendering,
        decoded: (r.resp_decoded || r.resp_pretty) && !rendering,
    }
}

/// Recast's context line hints (U2, shell.md L7 "Recast's line"): each
/// item's strip text, the target's split, the history position, Scry's
/// anchor and the group position.
pub(crate) fn context_hints(r: &Recast, ids: &Ids, cx: &RenderCx) -> ContextHints {
    let mut hints = ContextHints::default();
    let tabs = r.set.tabs();
    let titles = strip_titles(tabs, MAX_TAB_TITLE, QUERY_HINT);
    // Q3: a collapsed group is one item (`▶ (3)`); a marked item carries
    // Mark rows' `+`.
    for (i, folded) in super::group::folded_tabs(&r.set, &r.group_ui.collapsed) {
        let (Some(t), Some(title)) = (tabs.get(i), titles.get(i)) else {
            continue;
        };
        let edited = r.tabs.get(&t.id()).is_some_and(|u| u.edited);
        // Scry: the tab holding anchor A, while another is shown.
        let anchor = if r.holds_anchor_elsewhere(t.id()) {
            " ·A"
        } else {
            ""
        };
        let mark = if r.marks.contains(&t.id()) { "+ " } else { "" };
        let fold = folded.map(|n| format!("▶ ({n}) ")).unwrap_or_default();
        hints.tabs.insert(
            ids.tabs
                .child(&hexe_core::tree::NodeKey::RecastTab(t.id().0)),
            (format!("{mark}{fold}{} {title}{anchor}", t.id().0), edited),
        );
    }
    let Some((tab, ui)) = r.active_ui() else {
        return hints;
    };
    hints.target = Some(match tab.target() {
        Some(t) => {
            // F2: compact; the `Host` header stays in the request (F1).
            let (scheme, rest) = super::input::compact_target(t);
            TargetHint {
                scheme,
                authority: display_text(&rest, u16::MAX),
                unset: None,
            }
        }
        None => {
            let action = Action::RecastEditTarget;
            let text = match cx.labels.primary_full(&action, &r.pane_chain(REQUEST)) {
                Some(k) => format!("not set · {k} or click to set it"),
                None => "not set · click here to set it".to_owned(),
            };
            TargetHint {
                unset: Some(text),
                ..TargetHint::default()
            }
        }
    });
    hints.target_focused = cx.show_focus && r.modal.is_none();
    // Each fact once: the attempts and the position are the action row's
    // cells (§A.5); the line keeps neither.
    let _ = ui;
    if let (Some(a), Some(list)) = (r.anchor_attempt(tab.id()), ids.attempts) {
        hints.anchor = Some(list.child(&hexe_core::tree::NodeKey::Ordinal(
            u32::try_from(a).unwrap_or(u32::MAX),
        )));
    }
    // Q3: the status line names the group (`Recast › login flow · 3 of
    // 3`); the context line itself is unchanged.
    let dialog = r.modal.is_some() || r.group_dialog.is_some() || r.settings.dialog.is_some();
    if let Some(g) = r.set.group_of(tab.id()).filter(|_| !dialog) {
        let at = g.position(tab.id()).map_or(0, |i| i + 1);
        // Scry: anchor A in another member of this group says which.
        let anchor = r
            .scry_anchor
            .filter(|(id, _)| *id != tab.id())
            .and_then(|(id, _)| g.position(id))
            .map(|i| format!(" · A in {}", i + 1))
            .unwrap_or_default();
        hints.position = Some(format!(
            "Recast › {} · {at} of {}{anchor}",
            display_text(g.name(), 24),
            g.members().len()
        ));
    } else if let Some(hit) = r.hit_position().filter(|_| !dialog) {
        // F14: where the walk through the search's hits is.
        hints.position = Some(format!("Recast › {hit}"));
    }
    // The tab list or its search has the keys: the status line says so
    // (the place is no pane's).
    if r.list.has_keys() && !dialog {
        let place = if r.list.typing { "Search" } else { "Tab list" };
        hints.position = Some(format!("Recast › {place}"));
    }
    hints
}

/// Recast's lens context line (U2, shell.md L7): the chip, the item
/// switcher, `to <target>`, the attempts strip and the history position,
/// drawn by the shell from what the tree's `TabList`, target and attempts
/// nodes say ([`crate::ui::roles::context`]).
pub(crate) fn context_line<'a>(
    r: &'a Recast,
    cx: &RenderCx,
) -> crate::shell::context_line::ContextLine<'a> {
    let built = super::tree::build(r, &tree_cx(r, cx, None, false));
    let ids = built.ids;
    let tree = TreeBuilder::new().build(built.spec);
    let hints = context_hints(r, &ids, cx);
    let mut paint = Paint::new();
    if let (Some(id), Some(input)) = (ids.target, &r.target_edit) {
        paint.put(id, PaintItem::Input(input));
    }
    let actions = crate::ui::roles::Actions(&built.resolve);
    crate::ui::roles::context::line(
        crate::tools::ToolId::Recast.title(),
        &tree,
        // With the page drawn the tab list is there, not on the line.
        tree.get(ids.tabs).filter(|_| !r.page_shown(cx)),
        ids.target.and_then(|id| tree.get(id)),
        None,
        None,
        &hints,
        &actions,
        &paint,
    )
}

/// The attempts of the shown item as the action row draws them: its
/// cells, widest form (§A.5).
#[cfg(test)]
pub(crate) fn attempts(r: &Recast) -> Vec<crate::ui::roles::toolbar::Cell> {
    let built = super::tree::build(
        r,
        &TreeCx {
            show_focus: true,
            one: false,
            scope_enforced: true,
            points_key: None,
            page: true,
            rail: false,
        },
    );
    built
        .ids
        .attempts
        .and_then(|id| built.hints.get(&id))
        .and_then(|h| h.strips.first().cloned())
        .unwrap_or_default()
}

/// The request border's caveat when the shown attempt went on the wire as
/// other bytes than the pane shows, longest form first: an `HTTP/2` request
/// downgraded to HTTP/1.1 (QA-197, the pane shows the sent bytes), or one
/// whose `{{name}}` placeholders the variable store filled (QA-2439: the
/// pane keeps the placeholders; the bytes sent are the history row's).
///
/// `plain`: the note for `{{name}}`s that came with the request; it comes
/// after the attempt's own notes.
fn sent_caveats(tab: &RecastTab, plain: Option<&[String]>) -> Option<Vec<String>> {
    let item = tab.shown_item()?;
    let mut other = other_sent_caveats(item);
    if let (Some((forms, short)), Some(p)) = (other.as_mut(), plain.and_then(<[_]>::last)) {
        let with: Vec<String> = forms.iter().map(|f| format!("{f} · {p}")).collect();
        forms.splice(0..0, with);
        *short = format!("{short} · {p}");
    } else if let Some(p) = plain.and_then(<[_]>::last) {
        if !item.withheld.is_empty() {
            other = Some((Vec::new(), p.clone()));
        }
    }
    // QA-2431: a placeholder left as typed went out as `{{name}}`; said
    // first (the request on the wire is not what the user may expect), with
    // the attempt's other notes after it when they fit.
    match withheld_caveats(&item.withheld, item.withheld_why) {
        Some(forms) => Some(with_other_notes(forms, other.as_ref())),
        None => other.map(|(forms, _)| forms),
    }
}

/// The notes of an attempt other than the withheld one, longest form
/// first, and their shortest whole wording for a merged note: an `HTTP/2`
/// request downgraded to HTTP/1.1, a pre-send hook, filled variables.
fn other_sent_caveats(item: &hexe_core::recast::HistoryItem) -> Option<(Vec<String>, String)> {
    if item.downgraded_h2 {
        return Some((
            vec![
                "! sent as HTTP/1.1 · server did not offer h2".to_owned(),
                "! sent as HTTP/1.1 · no h2".to_owned(),
                "sent as HTTP/1.1".to_owned(),
            ],
            "sent as HTTP/1.1".to_owned(),
        ));
    }
    // P0.3: a pre-send hook changed the request on the way out; the pane
    // keeps it as written. Variables filled too are named as well.
    if let Some((first, rest)) = item.hooks.split_first() {
        let first = crate::ui::escape::escaped_text(first);
        let which = match rest.len() {
            0 => format!("hook {first}"),
            1 => format!("{first} and 1 hook"),
            n => format!("{first} and {n} hooks"),
        };
        // Narrower forms keep the hook's id before they drop it (QA-2452).
        if item.variables_filled() {
            return Some((
                vec![
                    format!("{which} + {{{{variables}}}} applied on cast · sent bytes in Logger"),
                    format!("{which} + vars applied on cast"),
                    format!("{which} + vars applied"),
                    "hooks applied".to_owned(),
                ],
                format!("{which} + vars applied"),
            ));
        }
        return Some((
            vec![
                format!("{which} applied on cast · sent bytes in Logger"),
                format!("{which} applied on cast"),
                format!("{which} applied"),
                "hooks applied".to_owned(),
            ],
            format!("{which} applied"),
        ));
    }
    item.written.is_some().then(|| {
        (
            vec![
                "{{variables}} applied on cast · sent bytes in Logger".to_owned(),
                "{{variables}} applied on cast".to_owned(),
                "vars applied".to_owned(),
            ],
            "vars applied".to_owned(),
        )
    })
}

/// The withheld note's `forms` with the attempt's `other` note kept: each
/// form with the other note's short wording after it (merged, when that
/// fits), then with `· +1 note`, and last the shortest form alone.
fn with_other_notes(forms: Vec<String>, other: Option<&(Vec<String>, String)>) -> Vec<String> {
    let Some((_, short)) = other else {
        return forms;
    };
    let mut out: Vec<String> = forms.iter().map(|f| format!("{f} · {short}")).collect();
    out.extend(forms.iter().map(|f| format!("{f} · +1 note")));
    // Then the two shortest alone: the first name (QA-2746), then `vars`.
    let bare = forms.len().saturating_sub(2);
    out.extend(forms.into_iter().skip(bare));
    out
}

/// Cells a withheld placeholder's name takes in the border note at most.
const WITHHELD_NAME_CELLS: u16 = 20;

/// `{{token}}`, `{{token}} and 2 more`: the names a cast left as typed.
fn withheld_names(withheld: &[String]) -> Option<String> {
    let (first, rest) = withheld.split_first()?;
    let name = super::display_text(first, WITHHELD_NAME_CELLS);
    Some(match rest.len() {
        0 => format!("{{{{{name}}}}}"),
        n => format!("{{{{{name}}}}} and {n} more"),
    })
}

/// True when the names were left because only another origin's `[target]`
/// table binds them (the scope is not why).
fn other_origin(why: Option<hexe_core::vars::WithheldWhy>) -> bool {
    why == Some(hexe_core::vars::WithheldWhy::OtherOrigin)
}

/// `{{token}}`, `{{token}} +2`: [`withheld_names`] in its short form.
fn withheld_short(withheld: &[String]) -> Option<String> {
    let (first, rest) = withheld.split_first()?;
    let name = super::display_text(first, WITHHELD_NAME_CELLS);
    Some(match rest.len() {
        0 => format!("{{{{{name}}}}}"),
        n => format!("{{{{{name}}}}} +{n}"),
    })
}

/// The border note for `{{name}}`s a cast left as typed (QA-2431), longest
/// first: `! {{token}} not filled · host not in scope` (the reason as it
/// was at the cast, `why`; `… and 2 more …` for several), then without the
/// reason, then `! {{token}} +2 not filled · scope` (QA-2746), then `! vars
/// not filled · scope`. `None` when nothing was
/// withheld.
pub(super) fn withheld_caveats(
    withheld: &[String],
    why: Option<hexe_core::vars::WithheldWhy>,
) -> Option<Vec<String>> {
    use hexe_core::vars::WithheldWhy as W;
    let which = withheld_names(withheld)?;
    let reason = match why {
        Some(W::NoScopeRule) => Some("no scope rule"),
        Some(W::HostOutOfScope) => Some("host not in scope"),
        Some(W::RequestOutOfScope) => Some("request not in scope"),
        Some(W::OtherOrigin) => Some("not this origin"),
        Some(W::Undefined) => Some("not defined"),
        // An attempt recorded before the reason was kept.
        None => None,
    };
    let mut forms = Vec::new();
    if let Some(reason) = reason {
        forms.push(format!("! {which} not filled · {reason}"));
    }
    forms.push(format!("! {which} not filled"));
    // QA-2746 (QA-2492): the short form still names the first variable and
    // counts the others: `! {{token}} +1 not filled · scope`.
    let short = withheld_short(withheld)?;
    forms.push(if why == Some(W::Undefined) {
        format!("! {short} not defined")
    } else if other_origin(why) {
        format!("! {short} not filled · [target]")
    } else {
        format!("! {short} not filled · scope")
    });
    // The name outlasts the reason.
    if why != Some(W::Undefined) {
        forms.push(format!("! {short} not filled"));
    }
    forms.push(if why == Some(W::Undefined) {
        "! vars not defined".to_owned()
    } else if other_origin(why) {
        "! vars not filled · [target]".to_owned()
    } else {
        "! vars not filled · scope".to_owned()
    });
    Some(forms)
}

/// What to do about the withheld names, for the status line while the
/// request pane has the focus (lens shell; the rule is too short for it),
/// longest first. Each form is whole: the status line picks the widest
/// that fits and never cuts one of these.
pub(super) fn withheld_detail(
    withheld: &[String],
    why: Option<hexe_core::vars::WithheldWhy>,
) -> Vec<String> {
    let Some(which) = withheld_names(withheld) else {
        return Vec::new();
    };
    if why == Some(hexe_core::vars::WithheldWhy::Undefined) {
        return vec![
            format!("{which} not filled: no variable of that name · Variables… defines one"),
            format!("{which} not filled · not defined"),
        ];
    }
    if other_origin(why) {
        return vec![
            format!("{which} not filled: only another origin's [target] table has it"),
            format!("{which} not filled · not this origin"),
        ];
    }
    let it = if withheld.len() > 1 { "them" } else { "it" };
    vec![
        format!("{which} not filled: add a scope include rule, or move {it} to a [target] table"),
        format!("{which} not filled · add a scope rule or a [target] table"),
        format!("{which} not filled · add a scope rule"),
    ]
}

/// The rule title's tag for a cast that left a `{{name}}` as typed.
pub(crate) const WITHHELD_TAG: &str = "not filled";

/// The title of a rule too narrow for the note on recorded names.
pub(super) const PLAIN_TAG: &str = "names as text";

/// The short form of [`sent_caveats`] (the notes' own word, `applied`) a narrow request rule's title
/// carries when no note fits beside it (QA-2452).
fn sent_tag(tab: &RecastTab) -> Option<&'static str> {
    let item = tab.shown_item()?;
    if !item.withheld.is_empty() {
        Some(WITHHELD_TAG)
    } else if item.downgraded_h2 {
        Some("sent h1.1")
    } else if !item.hooks.is_empty() {
        Some("hook applied")
    } else {
        item.written.is_some().then_some("vars applied")
    }
}
