//! Session templates in Recast (L7): opening a discovered URL, the notice
//! row naming where the request came from, and the `Alt+T` picker.
//!
//! - [`Action::SendUrlToRecast`] asks the engine
//!   ([`EngineHandle::recast_template`](crate::engine::EngineHandle::recast_template))
//!   for the request under `[target] url_template`; the answer opens a tab
//!   (nothing is sent, rule 9) that remembers the URL, the host and the
//!   template's [`TemplateSource`].
//! - The notice row ([`notice_text`]) is muted and clickable; it and
//!   `Alt+T` ([`Action::RecastTemplateChange`]) ask the engine again for
//!   the origin's candidates (history may have grown) and open a menu of
//!   them plus `Plain GET (no session)`.
//! - A pick ([`Action::RecastTemplatePick`]) rebuilds the tab's request
//!   and target as one undoable edit.

use hexe_core::assets::HostId;
use hexe_core::history::{HistoryId, ToolSource};
use hexe_core::recast::template::{PlainWhy, TemplateCandidate, TemplatePick, TemplateSource};
use hexe_core::recast::TabId;

use super::{display_text, sent_toast, Recast, REQUEST, TOAST_CELLS};
use crate::action::Action;
use crate::engine::template::{TemplateAsk, TemplateReply};
use crate::engine::RequestId;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx};

/// Longest path shown in a picker row (cells).
const PICK_PATH: u16 = 40;

/// What a tab opened from a URL remembers (L7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabTemplate {
    /// The URL it was opened for.
    pub url: String,
    /// The asset host (the connection is pinned to its address).
    pub host_id: HostId,
    /// Where the request came from.
    pub source: TemplateSource,
    /// The origin's candidates, as last answered.
    pub candidates: Vec<TemplateCandidate>,
    /// The exact request bytes this template built (QA-218). The notice row
    /// only claims the template while the editor still holds these bytes; an
    /// edit — including `Ctrl+Z` undoing the template application — diverges
    /// from them and the row stops claiming a source until it is re-picked.
    pub built: Vec<u8>,
}

impl TabTemplate {
    /// The values Ritual takes as positions while the request is still what
    /// an API description gave (OPENAPI).
    pub fn positions(&self, bytes: &[u8]) -> Vec<std::ops::Range<usize>> {
        match &self.source {
            TemplateSource::Description { points, .. } if self.matches(bytes) => points.clone(),
            _ => Vec::new(),
        }
    }

    /// Whether `bytes` are still exactly what this template built (QA-218).
    pub fn matches(&self, bytes: &[u8]) -> bool {
        self.built == bytes
    }
}

/// What a template request to the engine is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Open a new tab with the answer.
    Open,
    /// Rebuild this tab's request with the answer.
    Rebuild(TabId),
    /// Refresh this tab's candidates and open the picker.
    Picker(TabId),
    /// Open the operation in Ritual, its values as positions (OPENAPI).
    Ritual,
}

/// `proxy 12:03` (UTC, as the history table's clock).
fn when(tool: &ToolSource, started: std::time::SystemTime) -> String {
    let clock = columns::clock(started);
    let hm = clock.get(..5).unwrap_or(&clock);
    format!("{} {hm}", tool.as_db())
}

/// `Cookie, Authorization carried` or `no session headers`.
fn carried_text(carried: &[String]) -> String {
    if carried.is_empty() {
        "no session headers".to_owned()
    } else {
        format!("{} carried", carried.join(", "))
    }
}

/// `Cookie +1 carried`: the first header and how many more (the short
/// form [`notice_fit`] falls back to).
fn carried_short(carried: &[String]) -> String {
    match carried {
        [] => "no session headers".to_owned(),
        [one] => format!("{one} carried"),
        [first, rest @ ..] => format!("{first} +{} carried", rest.len()),
    }
}

/// The notice row's text in at most `cells` cells (L7 UX review 1): the
/// full text if it fits; else without the `proxy 12:03` part; else with
/// the header list shortened to `Cookie +1 carried`; else the path is cut
/// so that `… carried` (or the plain-request reason's end) always stays.
pub fn notice_fit(t: &TabTemplate, cells: u16) -> String {
    let (full, _) = notice_text(t);
    if crate::ui::width(&full) <= cells {
        return full;
    }
    let (head, tails): (String, Vec<String>) = match &t.source {
        TemplateSource::History {
            id,
            method,
            path,
            carried,
            ..
        } => {
            let head = format!("Template: {id} {} ", columns::clean(method));
            let path = columns::clean(path);
            let tails = vec![
                format!("{path} · {}", carried_text(carried)),
                format!("{path} · {}", carried_short(carried)),
            ];
            // Last resort: cut the path, keep `· … carried` whole.
            let tail = format!(" · {}", carried_short(carried));
            let room = cells
                .saturating_sub(crate::ui::width(&head))
                .saturating_sub(crate::ui::width(&tail));
            let cut = format!("{}{tail}", display_text(&path, room.max(1)));
            (head, [tails, vec![cut]].concat())
        }
        TemplateSource::Ffuf { job, carried } => (
            format!("Template: ffuf job {job} · "),
            vec![carried_short(carried)],
        ),
        TemplateSource::Description { placeholder, .. } => {
            let short = if *placeholder {
                "API description · fill in the _HERE credential"
            } else {
                "API description · example values"
            };
            return display_text(short, cells);
        }
        TemplateSource::Plain(_) => return display_text(&full, cells),
    };
    for tail in &tails {
        let s = format!("{head}{tail}");
        if crate::ui::width(&s) <= cells {
            return s;
        }
    }
    // Narrower than the head itself: what fits.
    display_text(
        &format!("{head}{}", tails.last().map_or("", String::as_str)),
        cells,
    )
}

/// The notice row's text once the request has been edited away from what the
/// template built (QA-218): the row stops claiming the template and invites a
/// re-pick, fit to `cells`. The picker is still offered (`M-T change`).
pub fn diverged_fit(cells: u16) -> String {
    display_text(
        "Request edited · no longer the template · M-T re-pick",
        cells,
    )
}

/// The notice row's text (without the key part) and whether the picker
/// has anything to offer (the row then ends `M-T change`).
pub fn notice_text(t: &TabTemplate) -> (String, bool) {
    let offer = !t.candidates.is_empty();
    let text = match &t.source {
        TemplateSource::History {
            id,
            tool,
            method,
            path,
            started,
            carried,
            ..
        } => format!(
            "Template: {id} {} {} · {} · {}",
            columns::clean(method),
            columns::clean(path),
            when(tool, *started),
            carried_text(carried)
        ),
        TemplateSource::Ffuf { job, carried } => {
            format!("Template: ffuf job {job} · {}", carried_text(carried))
        }
        TemplateSource::Description { placeholder, .. } => {
            let auth = if *placeholder {
                " · the credential is a placeholder"
            } else {
                ""
            };
            format!("From the API description · example values{auth}")
        }
        TemplateSource::Plain(why) => match why {
            PlainWhy::NoHistory => {
                "No history for this origin · plain request · browse it to carry your session"
                    .to_owned()
            }
            PlainWhy::OutOfScope => {
                "History for this origin is out of scope · plain request".to_owned()
            }
            PlainWhy::Chosen => "Template: plain GET (no session)".to_owned(),
            PlainWhy::Setting => "Template: plain GET · url_template = \"plain\"".to_owned(),
            PlainWhy::Unavailable => "History unavailable · plain request".to_owned(),
        },
    };
    // Picking `Plain GET` is always possible once a template was used.
    let offer = offer
        || matches!(
            t.source,
            TemplateSource::History { .. } | TemplateSource::Ffuf { .. }
        );
    (text, offer)
}

/// The history entry a tab's template came from, if any.
fn current_id(source: &TemplateSource) -> Option<HistoryId> {
    match source {
        TemplateSource::History { id, .. } => Some(*id),
        _ => None,
    }
}

/// The picker of `t`: its candidates (newest first), then `Plain GET`.
pub fn picker(t: &TemplateTabView<'_>) -> Menu {
    let current = current_id(t.source);
    let mut entries: Vec<Entry> = t
        .candidates
        .iter()
        .map(|c| {
            let status = c.status.map_or_else(|| "—".to_owned(), |s| s.to_string());
            // Name the headers, not just "session" (L7 UX review 4).
            // Before the time, so a narrow menu cuts the time, not this.
            let session = match (c.cookie, c.authorization) {
                (true, true) => " · Cookie, Auth",
                (true, false) => " · Cookie",
                (false, true) => " · Auth",
                (false, false) => "",
            };
            Item::new(Action::RecastTemplatePick(Some(c.id)))
                .label(format!(
                    "{} {} {}{session} · {status} · {}",
                    c.id,
                    columns::clean(&c.method),
                    display_text(&c.path, PICK_PATH),
                    when(&c.tool, c.started),
                ))
                .checked(current == Some(c.id))
                .into()
        })
        .collect();
    if !entries.is_empty() {
        entries.push(Entry::Separator);
    }
    entries.push(
        Item::new(Action::RecastTemplatePick(None))
            .label("Plain GET (no session)")
            .checked(matches!(t.source, TemplateSource::Plain(_)))
            .into(),
    );
    let mut m = Menu::new(entries);
    m.select_first();
    m
}

/// The parts of a [`TabTemplate`] the picker reads.
pub struct TemplateTabView<'a> {
    /// The tab's template source.
    pub source: &'a TemplateSource,
    /// Its candidates.
    pub candidates: &'a [TemplateCandidate],
}

impl Recast {
    /// Asks the engine for the request `ask` names (L7).
    pub(super) fn ask_template(&mut self, ask: TemplateAsk, asked: Asked, cx: &mut ToolCx) {
        let Some(engine) = cx.engine() else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let request = engine.recast_template(ask);
        self.templates_asked.insert(request, asked);
    }

    /// Notes an answer the engine will send for `request` (tests).
    #[cfg(test)]
    pub(super) fn expect_template(&mut self, request: RequestId, asked: Asked) {
        self.templates_asked.insert(request, asked);
    }

    /// `Alt+T` or a click on the notice row: fresh candidates, then the
    /// picker.
    pub(super) fn change_template(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            cx.toast_keys(super::NO_REQUEST, ToastLevel::Info);
            return;
        };
        let Some(t) = self.tabs.get(&id).and_then(|u| u.template.as_ref()) else {
            cx.toast(
                "Only for tabs opened from a URL · Target sends them",
                ToastLevel::Info,
            );
            return;
        };
        if matches!(t.source, TemplateSource::Description { .. }) {
            // A session template is a `GET` of the bare URL; the operation
            // has its own method, values and `{parameters}`.
            cx.toast("Its values are examples · edit them here", ToastLevel::Info);
            return;
        }
        let (url, host) = (t.url.clone(), t.host_id);
        if cx.engine().is_none() {
            // Offline (tests, startup): the candidates as last answered.
            self.open_picker(id, cx);
            return;
        }
        let ask = TemplateAsk {
            url,
            host_id: host,
            pick: TemplatePick::Plain,
            method: None,
        };
        self.ask_template(ask, Asked::Picker(id), cx);
    }

    /// Opens the picker of tab `id`.
    fn open_picker(&mut self, id: TabId, cx: &mut ToolCx) {
        let Some(t) = self.tabs.get(&id).and_then(|u| u.template.as_ref()) else {
            return;
        };
        let (_, offer) = notice_text(t);
        if !offer {
            cx.toast(
                "No history for this origin · browse it to carry your session",
                ToastLevel::Info,
            );
            return;
        }
        let m = picker(&TemplateTabView {
            source: &t.source,
            candidates: &t.candidates,
        });
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(m),
        )));
    }

    /// A picker row: rebuild the active tab from history entry `pick`
    /// (`None`: plain GET).
    pub(super) fn pick_template(&mut self, pick: Option<HistoryId>, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            return;
        };
        let Some(t) = self.tabs.get(&id).and_then(|u| u.template.as_ref()) else {
            return;
        };
        let (url, host) = (t.url.clone(), t.host_id);
        let pick = pick.map_or(TemplatePick::Plain, TemplatePick::History);
        let ask = TemplateAsk {
            url,
            host_id: host,
            pick,
            method: None,
        };
        self.ask_template(ask, Asked::Rebuild(id), cx);
    }

    /// The engine's answer to a template request.
    pub(super) fn on_template(
        &mut self,
        request: RequestId,
        result: &Result<Box<TemplateReply>, String>,
        cx: &mut ToolCx,
    ) {
        let Some(asked) = self.templates_asked.remove(&request) else {
            return;
        };
        let reply = match result {
            Ok(r) => r,
            Err(e) => {
                let what = match asked {
                    Asked::Open | Asked::Ritual => "Not opened",
                    Asked::Rebuild(_) | Asked::Picker(_) => "Template not changed",
                };
                cx.toast(
                    display_text(&format!("{what} · {e}"), TOAST_CELLS),
                    ToastLevel::Error,
                );
                return;
            }
        };
        let built = &reply.built;
        let remembered = TabTemplate {
            url: reply.url.clone(),
            host_id: reply.host_id,
            source: built.source.clone(),
            candidates: built.candidates.clone(),
            built: built.request.as_bytes().to_vec(),
        };
        match asked {
            Asked::Ritual => cx.request(AppRequest::SendToRitual {
                request: built.request.clone(),
                target: built.target.clone(),
                positions: match &built.source {
                    TemplateSource::Description { points, .. } => points.clone(),
                    _ => Vec::new(),
                },
            }),
            Asked::Open => {
                let tab = hexe_core::recast::RecastTab::from_message(
                    built.request.clone(),
                    built.target.clone(),
                );
                let id = self.open(tab);
                if let Some(ui) = self.tabs.get_mut(&id) {
                    ui.template = Some(remembered);
                }
                self.panes.set_focus(REQUEST);
                cx.toast_keys(sent_toast(id), ToastLevel::Success);
            }
            Asked::Picker(id) => {
                let Some(ui) = self.tabs.get_mut(&id) else {
                    return;
                };
                if let Some(t) = ui.template.as_mut() {
                    t.candidates = remembered.candidates;
                }
                if self.set.active_id() == Some(id) {
                    self.open_picker(id, cx);
                }
            }
            Asked::Rebuild(id) => {
                let Some(ui) = self.tabs.get_mut(&id) else {
                    cx.toast("That Recast tab was closed", ToastLevel::Info);
                    return;
                };
                let outcome = ui
                    .request
                    .replace_all_as(built.request.as_bytes(), hexe_core::http::EditSource::Built);
                if let Some(r) = outcome_refusal(&outcome) {
                    cx.toast(r, ToastLevel::Info);
                    return;
                }
                ui.template = Some(remembered);
                if let Some(tab) = self.set.tab_mut(id) {
                    tab.set_target(Some(built.target.clone()));
                }
                self.commit_edit(id);
                cx.toast_keys(
                    "Template changed · {editor.undo} undoes it",
                    ToastLevel::Info,
                );
            }
        }
    }
}

/// Why an editor refused the rebuilt request, if it did.
fn outcome_refusal(o: &crate::editor::EditorOutcome) -> Option<&'static str> {
    match o {
        crate::editor::EditorOutcome::Rejected(r) => Some(r.message()),
        _ => None,
    }
}

/// BX5: the `From the browser` line's text after its label: `page #12 ·
/// GET https://shop.example/cart · wire bytes, not sent`, with the page it
/// came from when it was another URL (`· on https://shop.example/`). The
/// request and the page are a target's text (the caller escapes it).
///
/// At most `max` characters: only the request and the page are cut (in the
/// middle, so both ends stay), never what it is or `how()` (`1 file left
/// out, not sent`), and the page's host stays readable (BX5 review).
pub fn browser_text(p: &crate::engine::bridge::Provenance, max: usize) -> String {
    use crate::ui::kit::form::middle_cut;
    const SEP: usize = 3; // " · "
    let what = p.what();
    let how = p.how();
    let page = p
        .page
        .as_ref()
        .filter(|page| !p.request.ends_with(page.as_str()));
    let len = |t: &str| t.chars().count();
    let fixed = len(&what) + len(&how) + SEP * 2 + page.map_or(0, |_| SEP + 3);
    let room = max.saturating_sub(fixed);
    let (req_room, page_room) = match page {
        Some(_) => (room - room / 2, room / 2),
        None => (room, 0),
    };
    let cut = |t: &str, n: usize| middle_cut(t, u16::try_from(n).unwrap_or(u16::MAX));
    let mut parts = vec![what, cut(&p.request, req_room)];
    if let Some(page) = page {
        parts.push(format!("on {}", cut(page, page_room)));
    }
    parts.push(how);
    parts.join(" · ")
}
