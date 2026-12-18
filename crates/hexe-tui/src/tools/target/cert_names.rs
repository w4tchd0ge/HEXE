//! Certificate names of a TLS result and the hosts-file copies (playtest
//! I2, I3) in the Map lens: the card's `Certificate names` rows, their
//! menu (`Copy hosts-file line`, `Copy command to add it`, `Copy name`),
//! and the copies themselves.
//!
//! Nothing is run and nothing is written: the text goes to the clipboard.
//! A name reaches it only when it is a plain host name
//! ([`hexe_core::assets::hosts_line`]): anything else is refused, never
//! escaped, and a refused name is never echoed in a toast. A wildcard
//! names no host a hosts file can hold and is skipped.
//!
//! Two paths. On a **name row** of the card the copy is that one name's
//! (the name is on the card, so nothing is read). Anywhere else (the
//! tree's service or host row, the palette) it is every name of the
//! service's newest TLS result; the Map lens reads a service's results
//! only when asked, so the first use asks off the UI thread, remembers
//! what was asked for ([`HostsPending`]) and finishes when the results
//! land, while the selection is still the one it was asked on.
//!
//! **Nothing unseen is copied** (QA-2914). The all-names line can hold
//! more names than the card lists (a certificate may name hosts that have
//! nothing to do with the scanned one, past the rows on screen), so it is
//! shown first: a preview dialog ([`hosts_preview`]) lists every name of
//! the line, the address they are mapped to and every name left out, and
//! only its `Copy` button copies. The dialog holds the line it showed, so
//! what is copied is what was read. The card's `+N more` row opens the
//! rest of the names as well.

use hexe_core::assets::hosts_line::{HostsLine, LeftOut, NameKind};
use hexe_core::assets::{HostId, ServiceId};

use super::actions::TargetCmd;
use super::card::{Act, Line};
use super::{sentence, Pending, Target, TargetApi, SURF_CARD};
use crate::action::Action;
use crate::dialog::Dialog;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx, ToolId};

/// The toast while a service's results are read for a hosts-file copy.
pub const READING_TOAST: &str = "Reading this service's TLS result · the copy follows";
/// The toast when the selection moved before the results landed.
pub const MOVED_TOAST: &str = "Not copied · the selection changed while the result was read";
/// Why a wildcard row offers no hosts-file line.
pub const WILDCARD_WHY: &str = "a wildcard names no host";
/// Why a row that is not a host name offers nothing.
pub const REFUSED_WHY: &str = "not a host name · refused";
/// Why an address row offers no hosts-file line.
pub const ADDRESS_WHY: &str = "an address needs no hosts-file line";
/// The menu rows of a certificate name.
pub const COPY_LINE: &str = "Copy hosts-file line";
/// See [`COPY_LINE`].
pub const COPY_COMMAND: &str = "Copy command to add it";
/// See [`COPY_LINE`].
pub const COPY_NAME: &str = "Copy name";

/// Why an address row offers no subdomain search.
pub const NO_DOMAIN_WHY: &str = "an address has no subdomains";
/// Why a single-label name offers no subdomain search.
pub const ONE_LABEL_WHY: &str = "not a domain";
/// The toast when the form opens (playtest I4).
pub const SUBFINDER_TOAST: &str = "subfinder is ready in Run a tool · nothing has run";

/// Second-level suffixes under which the registrable domain has three
/// labels (`shop.co.uk`). Not the public suffix list: a short table of
/// the common ones, and the form shows the domain before anything runs.
const TWO_LABEL_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "net.uk", "com.au", "net.au", "org.au",
    "edu.au", "gov.au", "co.nz", "org.nz", "net.nz", "co.jp", "ne.jp", "or.jp", "ac.jp", "com.br",
    "net.br", "org.br", "com.cn", "net.cn", "org.cn", "com.mx", "com.tr", "com.ar", "co.in",
    "net.in", "org.in", "co.za", "org.za", "co.kr", "or.kr", "com.sg", "com.hk", "com.tw", "co.il",
    "com.pl", "com.ua", "co.id", "com.my", "com.ph", "com.vn", "co.th",
];

/// The domain a subdomain search of certificate name `name` starts from
/// (playtest I4): the wildcard's `*.` dropped, then the registrable
/// domain as far as HEXE can tell (the last two labels; three under a
/// known second-level suffix). `Err`: why there is none. A name that is
/// not a plain host name is refused, as the hosts-file copies refuse it.
pub fn subfinder_domain(name: &str, kind: NameKind) -> Result<String, &'static str> {
    let host = match kind {
        NameKind::Host => name,
        NameKind::Wildcard => name.strip_prefix("*.").unwrap_or(name),
        NameKind::Address => return Err(NO_DOMAIN_WHY),
        NameKind::Other => return Err(REFUSED_WHY),
    };
    // The wildcard's rest must be a plain host name too.
    if hexe_core::assets::hosts_line::name_kind(host) != NameKind::Host {
        return Err(REFUSED_WHY);
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return Err(ONE_LABEL_WHY);
    }
    let tail = |n: usize| labels[labels.len().saturating_sub(n)..].join(".");
    let keep = if labels.len() >= 3 && TWO_LABEL_SUFFIXES.contains(&tail(2).as_str()) {
        3
    } else {
        2
    };
    Ok(tail(keep))
}

/// The preview's button that copies.
pub const PREVIEW_COPY: &str = "Copy";
/// The preview's key line.
pub const PREVIEW_KEYS: &str = "Enter copies · Esc cancels";
/// The preview's closing paragraph for the bare line.
pub const PREVIEW_LINE_NOTE: &str = "The names are what the scanned server's certificate claims. \
     Copy only if each one belongs to this host. Nothing is run and no file is written: the \
     line goes to the clipboard.";
/// The preview's closing paragraph for the command.
pub const PREVIEW_COMMAND_NOTE: &str = "The names are what the scanned server's certificate \
     claims. Copy only if each one belongs to this host. HEXE runs nothing: the command goes \
     to the clipboard and appends the line to /etc/hosts when you run it.";
/// Most characters of a left-out name the preview draws (the name is not
/// copied; a longer one ends in `…`).
const PREVIEW_NAME_MAX: usize = 96;

/// `3 names`, `1 name`.
fn names_word(n: usize) -> String {
    format!("{n} name{}", if n == 1 { "" } else { "s" })
}

/// The preview of an all-names hosts-file copy (QA-2914): the address,
/// **every** name the line holds (one row each), then every name left
/// out with the reason, then what `Copy` does. A review dialog: when it
/// is taller than the terminal its body scrolls and the buttons stay on
/// screen. The names are the scanned server's text, so their rows are
/// drawn exactly, through the escape model.
pub fn hosts_preview(line: &HostsLine, command: bool) -> Dialog {
    let address = line.line.split(' ').next().unwrap_or_default();
    let title = format!(
        "{} · {} for {address}",
        if command {
            "Copy command"
        } else {
            "Copy hosts-file line"
        },
        names_word(line.names.len()),
    );
    let mut message = vec![format!(
        "The line maps {} to {address}:",
        if line.names.len() == 1 {
            "this name"
        } else {
            "these names"
        }
    )];
    let mut exact = Vec::new();
    for name in &line.names {
        exact.push(message.len());
        message.push(format!("  {name}"));
    }
    if !line.left_out.is_empty() {
        message.push(format!(
            "Left out, not in the line ({}):",
            line.left_out.len()
        ));
        for (name, why) in &line.left_out {
            let why = match why {
                LeftOut::Wildcard => "wildcard",
                LeftOut::Refused => "not a host name",
                LeftOut::Cut => "over the limit of names in one line",
                // QA-2919: the counts add up; these two were not listed.
                LeftOut::Address => "address, not a name",
                LeftOut::Repeat => "same name again, in the line once",
            };
            let shown: String = if name.chars().count() > PREVIEW_NAME_MAX {
                let mut s: String = name.chars().take(PREVIEW_NAME_MAX).collect();
                s.push('…');
                s
            } else {
                name.clone()
            };
            exact.push(message.len());
            message.push(format!("  {shown}  ({why})"));
        }
    }
    message.push(
        if command {
            PREVIEW_COMMAND_NOTE
        } else {
            PREVIEW_LINE_NOTE
        }
        .to_owned(),
    );
    let mut d = Dialog::confirm(
        ToolId::Target,
        title,
        Vec::new(),
        PREVIEW_KEYS.to_owned(),
        PREVIEW_COPY,
        false,
    );
    d.message = message;
    d.paragraphs = true;
    d.exact = exact;
    // Read before it is copied: when it does not fit, it scrolls.
    d.review = true;
    d
}

/// A hosts-file copy waiting for a service's results (the first use).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostsPending {
    /// The selection it was asked on.
    at: (HostId, Option<ServiceId>),
    /// The services whose results were asked for.
    services: Vec<ServiceId>,
    /// The command, not the bare line.
    command: bool,
}

impl Target {
    /// The certificate name the card's selection stands on (its unescaped
    /// text and what it is), while the card has the focus and shows the
    /// standing node.
    pub(super) fn cert_row(&self) -> Option<(&str, NameKind)> {
        if !self.surface_on() || self.surface_panes.focus() != SURF_CARD || !self.card.current() {
            return None;
        }
        match self.card.selected_line().and_then(Line::act) {
            Some(Act::CertName { name, kind }) => Some((name.as_str(), *kind)),
            _ => None,
        }
    }

    /// The menu of the selected certificate name (keyboard and mouse):
    /// the three copies; a row that cannot be copied is greyed with its
    /// reason. `None` off a name row.
    pub(super) fn cert_menu(&self) -> Option<Menu> {
        let (_, kind) = self.cert_row()?;
        let line_why = match kind {
            NameKind::Host => None,
            NameKind::Wildcard => Some(WILDCARD_WHY),
            NameKind::Address => Some(ADDRESS_WHY),
            NameKind::Other => Some(REFUSED_WHY),
        };
        let name_why = (kind == NameKind::Other).then_some(REFUSED_WHY);
        let row = |cmd: TargetCmd, label: &'static str, why: Option<&'static str>| -> Entry {
            Item::new(Action::Target(cmd))
                .label(label)
                .enabled_if(why.is_none(), why.unwrap_or_default())
                .into()
        };
        // Playtest I4: the row names the domain it would search.
        let (name, _) = self.cert_row()?;
        let find: Entry = match subfinder_domain(name, kind) {
            Ok(domain) => Item::new(Action::Target(TargetCmd::MapFindSubdomains))
                .label(format!("Find subdomains of {domain}…"))
                .into(),
            Err(why) => Item::new(Action::Target(TargetCmd::MapFindSubdomains))
                .label("Find subdomains…")
                .enabled_if(false, why)
                .into(),
        };
        Some(Menu::new(vec![
            row(TargetCmd::ServicesCopyHostsLine, COPY_LINE, line_why),
            row(TargetCmd::ServicesCopyHostsCommand, COPY_COMMAND, line_why),
            row(TargetCmd::MapCopyCertName, COPY_NAME, name_why),
            Entry::Separator,
            find,
        ]))
    }

    /// `map.find_subdomains` (playtest I4): the Run a tool form opens with
    /// subfinder and the selected name's domain. Nothing runs: the form's
    /// own review, scope check and confirmation come first (rule 9).
    pub(super) fn find_subdomains(&mut self, cx: &mut ToolCx) {
        let Some((name, kind)) = self.cert_row() else {
            cx.toast(
                "Select a certificate name on the Map card first",
                ToastLevel::Info,
            );
            return;
        };
        match subfinder_domain(name, kind) {
            Ok(domain) => {
                cx.request(AppRequest::RunToolForm {
                    tool: "subfinder",
                    target: domain,
                });
                cx.toast(SUBFINDER_TOAST, ToastLevel::Info);
            }
            // The name is not echoed: it is the scanned server's text.
            Err(why) => cx.toast(format!("No subdomain search · {why}"), ToastLevel::Warn),
        }
    }

    /// `map.copy_cert_name`: the selected name itself. A name that is not
    /// a host name, a wildcard or an address is refused.
    pub(super) fn copy_cert_name(&mut self, cx: &mut ToolCx) {
        match self.cert_row() {
            Some((_, NameKind::Other)) => {
                cx.toast("Not copied · not a host name, refused", ToastLevel::Warn);
            }
            Some((name, _)) => cx.request(AppRequest::Copy {
                text: name.to_owned(),
                what: "name",
            }),
            None => cx.toast(
                "Select a certificate name on the Map card first",
                ToastLevel::Info,
            ),
        }
    }

    /// Copies the hosts-file line, or the command that appends it
    /// (playtest I3). On a name row of the card: that name's line. Else
    /// every name of the selected service's (or host's) TLS result, read
    /// first when the Map lens has not read it yet.
    pub(super) fn copy_hosts_line(
        &mut self,
        command: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if let Some((name, kind)) = self.cert_row() {
            let why = match kind {
                NameKind::Host => None,
                NameKind::Wildcard => Some(WILDCARD_WHY),
                NameKind::Address => Some(ADDRESS_WHY),
                NameKind::Other => Some(REFUSED_WHY),
            };
            if let Some(why) = why {
                cx.toast(
                    format!("Not copied · {}", why.replace(" · ", ", ")),
                    ToastLevel::Warn,
                );
                return;
            }
            let address = self
                .services
                .selection()
                .0
                .and_then(|h| h.addresses.first().copied());
            let Some(address) = address else {
                cx.toast("This host has no scanned address", ToastLevel::Info);
                return;
            };
            match HostsLine::new(address, [name]) {
                Ok(line) => self.put_hosts_line(&line, command, true, cx),
                Err(e) => cx.toast(sentence(&e.to_string()), ToastLevel::Info),
            }
            return;
        }
        // Every name: the results of the selection's services, read once.
        let (Some(h), svc) = self.services.selection() else {
            cx.toast("Select a service with a TLS scan", ToastLevel::Info);
            return;
        };
        let at = (h.id, svc.map(|s| s.id));
        let wanted: Vec<ServiceId> = match svc {
            Some(s) => vec![s.id],
            None => self.services.services_of(h.id).map(|s| s.id).collect(),
        };
        let missing: Vec<ServiceId> = wanted
            .iter()
            .copied()
            .filter(|id| self.services.results(*id).is_none())
            .collect();
        // A host row with a service already read that has a certificate
        // needs nothing more (the line is that service's).
        let has_cert = wanted.iter().any(|id| {
            self.services
                .results(*id)
                .is_some_and(|r| r.tls.first().is_some_and(|rec| rec.result.cert.is_some()))
        });
        if !has_cert && !missing.is_empty() {
            let Some(api) = api else {
                cx.toast("The engine is still starting · try again", ToastLevel::Info);
                return;
            };
            for id in &missing {
                self.services.want_results(*id, api);
            }
            self.hosts_pending = Some(HostsPending {
                at,
                services: missing,
                command,
            });
            cx.toast(READING_TOAST, ToastLevel::Info);
            return;
        }
        self.hosts_pending = None;
        match self.hosts_line() {
            Ok(line) => self.offer_hosts_line(line, command, cx),
            Err(why) => cx.toast(sentence(&why), ToastLevel::Info),
        }
    }

    /// An all-names line is shown before it is copied (QA-2914): the
    /// preview lists every name and what was left out, and its `Copy`
    /// copies exactly that line. One name with nothing left out (but an
    /// address or the same name again, which hide no name) has nothing
    /// more to show and is copied at once.
    fn offer_hosts_line(&mut self, line: HostsLine, command: bool, cx: &mut ToolCx) {
        if line.names.len() <= 1 && line.left_out.iter().all(|(_, why)| why.harmless()) {
            self.put_hosts_line(&line, command, true, cx);
            return;
        }
        let d = hosts_preview(&line, command);
        self.pending.ask(
            &d,
            Pending::HostsCopy {
                line: Box::new(line),
                command,
            },
        );
        cx.request(AppRequest::Confirm(Box::new(d)));
    }

    /// The preview's answer: `Copy` copies the line it showed.
    pub(super) fn hosts_preview_answered(
        &mut self,
        line: &HostsLine,
        command: bool,
        confirmed: bool,
        cx: &mut ToolCx,
    ) {
        // Closed either way: nothing "follows" any more (QA-2919).
        cx.request(AppRequest::DismissToast(READING_TOAST.to_owned()));
        if confirmed {
            // What was left out was listed in the preview: no second note.
            self.put_hosts_line(line, command, false, cx);
        }
    }

    /// A service's results landed: finishes the hosts-file copy that
    /// waited for them, once every one it asked for is here and only
    /// while the selection is still the one it was asked on.
    pub(super) fn hosts_pending_landed(&mut self, cx: &mut ToolCx) {
        let Some(p) = self.hosts_pending.as_ref() else {
            return;
        };
        if p.services
            .iter()
            .any(|id| self.services.results(*id).is_none())
        {
            return;
        }
        let Some(p) = self.hosts_pending.take() else {
            return;
        };
        // QA-2919: the reading is over, so its message goes, whether the
        // preview is then answered with Copy or Cancel (it stayed on the
        // status line under the dialog and after it).
        cx.request(AppRequest::DismissToast(READING_TOAST.to_owned()));
        let now = match self.services.selection() {
            (Some(h), svc) => Some((h.id, svc.map(|s| s.id))),
            _ => None,
        };
        if now != Some(p.at) {
            cx.toast(MOVED_TOAST, ToastLevel::Info);
            return;
        }
        match self.hosts_line() {
            Ok(line) => self.offer_hosts_line(line, p.command, cx),
            Err(why) => cx.toast(sentence(&why), ToastLevel::Info),
        }
    }

    /// Puts `line` (or its command) on the clipboard and, with `note`,
    /// says what was left out.
    fn put_hosts_line(&self, line: &HostsLine, command: bool, note: bool, cx: &mut ToolCx) {
        let text = if command {
            match line.command() {
                Some(c) => c,
                None => {
                    cx.toast("Not copied · the line is not plain text", ToastLevel::Warn);
                    return;
                }
            }
        } else {
            line.line.clone()
        };
        cx.request(AppRequest::Copy {
            text,
            what: if command {
                "command (run it yourself)"
            } else {
                "hosts-file line"
            },
        });
        let note = if note { line.note() } else { String::new() };
        if !note.is_empty() {
            cx.toast(
                format!(
                    "{} name{} in the line{note}",
                    line.names.len(),
                    if line.names.len() == 1 { "" } else { "s" }
                ),
                ToastLevel::Info,
            );
        }
    }
}
