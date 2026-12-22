//! HEXE's managed browser in the Tools tab (Q10, design note §3).
//!
//! The actions ([`BrowserCmd`], `browser.*`, listed in the palette and
//! help; **no default chord**: the keymap pass decides, `keybindings.md`
//! §3.11) run from anywhere; the app routes them here. `browser.launch`
//! asks the engine for a plan and shows it in the **confirm dialog** every
//! time (the argv-review pattern: the exact argv, wrapped, never cut,
//! confirmable only while shown in full). While the browser runs, the
//! Jobs table carries one strip: `● Browser · 127.0.0.1:41873 · 214
//! requests · 12 refused · [ Close ]`. When no browser can be used the strip
//! says why and what to install instead of a dialog.

use hexe_core::browser::policy::Refusal;

use crate::action::{Action, Category};
use crate::dialog::Dialog;
use crate::engine::browser::{BrowserNotice, BrowserPlanView, BrowserStatus};
use crate::tools::ToolId;

/// Something the user can do with HEXE's browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserCmd {
    /// Plan a launch and show the confirm dialog.
    Launch,
    /// Close the running browser.
    Close,
    /// Delete the project's kept browser profile (asks; refused while it
    /// runs).
    ResetProfile,
    /// Go to the Tools tab, where the browser's strip is.
    Show,
    /// The refused-hosts list (a menu: host, count, why; Add to scope on a
    /// row the scope can let through).
    RefusedHosts,
    /// A refused-hosts row: add the host at this index of the shown list
    /// to the project scope (through Target's scope path, with undo). A
    /// runtime row, not in the palette.
    AddRefused(u16),
    /// Switch the refused-hosts list between by count and by name, and show
    /// it again. A runtime row, not in the palette.
    SortRefused,
}

impl BrowserCmd {
    /// Every command, in palette order.
    pub fn all() -> Vec<BrowserCmd> {
        vec![
            Self::Launch,
            Self::Close,
            Self::ResetProfile,
            Self::Show,
            Self::RefusedHosts,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Launch => ("browser.launch", "Open HEXE's browser…"),
            Self::Close => ("browser.close", "Close HEXE's browser"),
            Self::ResetProfile => ("browser.reset_profile", "Reset HEXE's browser profile…"),
            Self::Show => ("browser.show", "Go to HEXE's browser status"),
            Self::RefusedHosts => (
                "browser.refused_hosts",
                "Show hosts HEXE's browser refused…",
            ),
            Self::AddRefused(_) => ("browser.refused_add_to_scope", "Add refused host to scope"),
            Self::SortRefused => ("browser.refused_sort", "Sort refused hosts"),
        };
        (id, title, Category::Proxy)
    }
}

/// How the refused-hosts list is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefusedSort {
    /// Most refused first (then by name).
    #[default]
    Count,
    /// By host name.
    Name,
}

/// Most refused hosts the list shows (the engine sends at most 50).
pub const REFUSED_SHOWN: usize = 50;

/// What the Tools tab knows about the browser.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserPanel {
    /// The running browser's last numbers.
    pub status: Option<BrowserStatus>,
    /// Why the last launch could not be planned (shown until the next one).
    pub unavailable: Option<String>,
    /// A plan was asked for and has not been answered.
    pub planning: bool,
    /// The refused-hosts list's order.
    pub sort: RefusedSort,
    /// The refused-hosts list as last shown (rows name an index into it, so
    /// a status arriving while the menu is open cannot shift a row).
    pub listed: Vec<(String, Refusal, u64)>,
    /// `[proxy] upstream_tls_verify = false` is written in the config
    /// (playtest B1: off is also the default, and only a user's own
    /// choice is drawn as a warning).
    pub upstream_explicit: bool,
}

/// The strip's words for `[proxy] upstream_tls_verify = false` (short, so
/// it fits next to the counts; the launch dialog says it in full).
pub const UPSTREAM_NOTE: &str = "upstream certificates not verified";

/// One part of the running strip, by how long it stays as the width
/// shrinks (lower sheds first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The text (host names escaped when drawn).
    pub text: String,
    /// Higher is kept longer.
    pub keep: u8,
    /// Drawn in the warn colour (`upstream certificates not verified`,
    /// when the user set it so).
    pub warn: bool,
    /// Drawn muted: a standing note (the same line under the default).
    pub muted: bool,
    /// A click opens the refused-hosts list.
    pub opens_list: bool,
}

/// What the strip shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Strip {
    /// The running browser: its segments, in order, joined by ` · `.
    Running(Vec<Segment>),
    /// Why none can run (wraps to two rows when it is long).
    Unavailable(String),
}

impl Strip {
    /// The whole text (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn text(&self) -> String {
        match self {
            Strip::Running(segs) => segs
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join(" · "),
            Strip::Unavailable(why) => format!("HEXE's browser: {why}"),
        }
    }

    /// The segments that fit `cells` (whole segments shed, lowest `keep`
    /// first; never fewer than the highest one).
    pub fn fitting(segs: &[Segment], cells: u16) -> Vec<&Segment> {
        let mut shown: Vec<&Segment> = segs.iter().collect();
        let fits = |v: &[&Segment]| {
            let w: usize = v
                .iter()
                .map(|s| usize::from(crate::ui::width(&s.text)))
                .sum::<usize>()
                + 3 * v.len().saturating_sub(1);
            w <= usize::from(cells)
        };
        while shown.len() > 1 && !fits(&shown) {
            let Some(at) = shown
                .iter()
                .enumerate()
                .min_by_key(|(i, s)| (s.keep, std::cmp::Reverse(*i)))
                .map(|(i, _)| i)
            else {
                break;
            };
            shown.remove(at);
        }
        shown
    }
}

/// Why a refused row cannot be added to scope (its menu tag).
fn always_refused(why: Refusal) -> &'static str {
    match why {
        Refusal::SelfTraffic => "self-traffic · always refused",
        Refusal::OwnPort => "HEXE's own port · always refused",
        Refusal::LinkLocal => "link-local · always refused",
        Refusal::Excluded => "excluded by scope · remove the exclude rule",
        Refusal::OutOfScope => "",
    }
}

/// What a notice asks the Jobs tool to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reaction {
    /// Nothing more.
    None,
    /// Show this toast.
    Toast(String, crate::toast::ToastLevel),
    /// Show the confirm dialog for this plan.
    Confirm(Box<BrowserPlanView>),
}

impl BrowserPanel {
    /// True while a browser runs.
    pub fn running(&self) -> bool {
        self.status.is_some()
    }

    /// Takes a notice in.
    pub fn on_notice(&mut self, n: &BrowserNotice) -> Reaction {
        use crate::toast::ToastLevel as L;
        match n {
            BrowserNotice::Planned(view) => {
                self.planning = false;
                self.unavailable = None;
                Reaction::Confirm(view.clone())
            }
            BrowserNotice::Unavailable(why) => {
                self.planning = false;
                self.unavailable = Some(why.clone());
                Reaction::Toast("HEXE's browser cannot start · see Tools".into(), L::Warn)
            }
            BrowserNotice::AlreadyOpen => {
                self.planning = false;
                Reaction::Toast("HEXE's browser is already open".into(), L::Info)
            }
            BrowserNotice::Started { port, .. } => {
                self.status = Some(BrowserStatus {
                    port: *port,
                    pid: 0,
                    requests: 0,
                    refused: 0,
                    self_traffic: 0,
                    hosts: Vec::new(),
                    stderr: Vec::new(),
                    throwaway: false,
                    upstream_unverified: false,
                });
                Reaction::Toast(
                    format!("HEXE's browser is open · 127.0.0.1:{port}"),
                    L::Success,
                )
            }
            BrowserNotice::Status(s) => {
                self.status = Some((**s).clone());
                Reaction::None
            }
            BrowserNotice::Closed(why) => {
                let had = self.status.take().is_some();
                if had {
                    // The reason may carry the browser's stderr (QA-1971):
                    // untrusted, so through the escape model.
                    let level = if why == "closed" { L::Info } else { L::Warn };
                    let why = crate::ui::escape::escaped_text(why);
                    Reaction::Toast(format!("HEXE's browser {why}"), level)
                } else {
                    Reaction::None
                }
            }
            BrowserNotice::ProfileReset(Ok(())) => {
                Reaction::Toast("HEXE's browser profile deleted".into(), L::Success)
            }
            BrowserNotice::ProfileReset(Err(e)) => Reaction::Toast(e.clone(), L::Error),
            // The app keeps the answer for the tutorial's and the
            // walkthrough's offer (playtest B4); the strip shows a launch's.
            BrowserNotice::Probed(_) => Reaction::None,
        }
    }

    /// The strip, when there is one: the running browser's numbers (whole
    /// segments, shed as the width shrinks: the most-refused host first,
    /// then the request count, then the address), or why none can run.
    pub fn strip(&self) -> Option<Strip> {
        if let Some(s) = &self.status {
            let seg = |text: String, keep: u8| Segment {
                text,
                keep,
                warn: false,
                muted: false,
                opens_list: false,
            };
            let mut v = vec![
                seg("Browser".to_owned(), 9),
                seg(format!("127.0.0.1:{}", s.port), 3),
                seg(format!("{} requests", s.requests), 4),
                Segment {
                    opens_list: s.refused > 0,
                    ..seg(format!("{} refused", s.refused), 8)
                },
            ];
            if s.upstream_unverified {
                // Playtest B1: off is the default, so the line is always
                // there. The user's own `false` is a warning that outlasts
                // the address and the request count; the default is a
                // muted note that gives way before them (at 80 columns the
                // numbers stay). The `!` carries it where colours do not
                // (16 colours, `none`).
                let text = format!("! {UPSTREAM_NOTE}");
                v.push(if self.upstream_explicit {
                    Segment {
                        warn: true,
                        ..seg(text, 7)
                    }
                } else {
                    Segment {
                        muted: true,
                        ..seg(text, 2)
                    }
                });
            }
            if let Some((host, _, n)) = s.hosts.first() {
                v.push(Segment {
                    opens_list: true,
                    ..seg(format!("most refused {host} ({n})"), 1)
                });
            }
            return Some(Strip::Running(v));
        }
        self.unavailable.clone().map(Strip::Unavailable)
    }

    /// The refused-hosts list as menu rows (`browser.refused_hosts`): a
    /// header, one row per host (`host · count`, why in the tag; Add to
    /// scope on a row the scope can let through, a disabled row saying
    /// "always refused" otherwise), then the sort toggle. Snapshots the
    /// list so the rows' indexes stay valid. `None` while no browser runs.
    pub fn refused_menu(&mut self) -> Option<Vec<crate::menu::Entry>> {
        use crate::menu::{Entry, Item};
        let status = self.status.as_ref()?;
        let mut hosts = status.hosts.clone();
        match self.sort {
            RefusedSort::Count => hosts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0))),
            RefusedSort::Name => hosts.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.cmp(&a.2))),
        }
        hosts.truncate(REFUSED_SHOWN);
        self.listed = hosts;
        let order = match self.sort {
            RefusedSort::Count => "most refused first",
            RefusedSort::Name => "by name",
        };
        let mut rows = vec![Entry::Header(if self.listed.is_empty() {
            "No host refused yet".to_owned()
        } else {
            format!("Refused hosts · {order}")
        })];
        for (i, (host, why, n)) in self.listed.iter().enumerate() {
            let shown =
                crate::tools::proxy::columns::fit(&crate::tools::proxy::columns::clean(host), 40);
            let item = Item::new(Action::Browser(BrowserCmd::AddRefused(
                u16::try_from(i).unwrap_or(u16::MAX),
            )))
            .label(format!("{shown} · {n}"));
            let item = if why.scope_allows() {
                item.tag(why.label())
            } else {
                item.disabled_explained(always_refused(*why))
            };
            rows.push(item.into());
        }
        if self.listed.len() > 1 {
            rows.push(Entry::Separator);
            let label = match self.sort {
                RefusedSort::Count => "Sort by name",
                RefusedSort::Name => "Sort by count",
            };
            rows.push(
                Item::new(Action::Browser(BrowserCmd::SortRefused))
                    .label(label)
                    .into(),
            );
        }
        Some(rows)
    }

    /// The host of shown row `i` when adding it to scope lets it through;
    /// else why not (one line).
    pub fn refused_to_add(&self, i: u16) -> Result<String, String> {
        let (host, why, _) = self
            .listed
            .get(usize::from(i))
            .ok_or_else(|| "That refused host is no longer listed".to_owned())?;
        if why.scope_allows() {
            Ok(host.clone())
        } else {
            Err(match why {
                Refusal::SelfTraffic => format!(
                    "{} is browser self-traffic · refused whatever the scope says · send it from Recast",
                    crate::tools::proxy::columns::fit(&crate::tools::proxy::columns::clean(host), 32)
                ),
                Refusal::Excluded => format!(
                    "{} is excluded by a scope rule · remove or turn off that rule in Map › Scope",
                    crate::tools::proxy::columns::fit(&crate::tools::proxy::columns::clean(host), 32)
                ),
                _ => format!(
                    "{} is refused whatever the scope says",
                    crate::tools::proxy::columns::fit(&crate::tools::proxy::columns::clean(host), 32)
                ),
            })
        }
    }
}

/// The confirm dialog of `plan` (note §3): what runs, through what, with
/// which trust and scope, then the exact argv. Every launch asks.
pub fn plan_dialog(plan: &BrowserPlanView) -> Dialog {
    let mut message = vec![
        format!("Browser   {}", plan.browser),
        format!("Proxy     {}", plan.proxy),
        format!("Profile   {}", plan.profile),
        format!("Trust     {}", plan.trust),
        format!("Outside scope   {}", plan.scope),
    ];
    // Hexglass (`docs/design/hexglass.md` §4): while it is loaded its flags
    // are one group in the argv, which names it (`docs/ux/browser.md`); else
    // the row says why it is not loaded.
    let grouped = plan.grouped.group.is_some();
    if !plan.extension.is_empty() && !grouped {
        message.push(format!("Extension {}", plan.extension));
    }
    // BX-E: the user's extensions, one line each (names and versions are
    // the extension's own text: escaped).
    for line in &plan.user_extensions {
        message.push(format!(
            "Extension {}",
            crate::ui::escape::escaped_text(line)
        ));
    }
    let mut warn = None;
    // The upstream-verification warning leads (QA-1773): it is the one
    // that hides errors the tester would otherwise see.
    let mut warnings: Vec<&String> = plan.warnings.iter().collect();
    warnings.sort_by_key(|w| w.as_str() != hexe_core::browser::launch::UPSTREAM_UNVERIFIED);
    for w in warnings {
        if warn.is_none() {
            warn = u16::try_from(message.len()).ok();
        }
        message.push(format!("! {w}"));
    }
    let mut d = Dialog::confirm(
        ToolId::Tools,
        "Open HEXE's browser",
        Vec::new(),
        "Enter launches it · Esc cancels".to_owned(),
        "Launch",
        false,
    )
    // The exact argv as a command block: wrapped between tokens with a
    // 2-cell hanging indent (a long path after its `/`s), escaped, never
    // cut (the argv-review pattern); Hexglass's flags one expandable token.
    .with_grouped_command(&plan.grouped);
    d.message = message;
    d.paragraphs = true;
    d.warn = warn;
    // Confirmable only while shown in full (QA-154).
    d.review = true;
    d
}

/// The reset-profile confirmation.
pub fn reset_dialog() -> Dialog {
    Dialog::destructive(
        ToolId::Tools,
        "Reset HEXE's browser profile?",
        vec![
            "Its cookies, logins and history for this project are deleted".to_owned(),
            "The next launch starts with a fresh, seeded profile".to_owned(),
        ],
        ("deletes it", "keeps it"),
        "Delete profile",
        Action::Browser(BrowserCmd::ResetProfile),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> BrowserPlanView {
        BrowserPlanView {
            id: 7,
            browser: "/usr/lib/chromium/chromium · Chromium 156.0.8078.79".into(),
            proxy: "127.0.0.1:41873 (this browser only)".into(),
            profile: "/p/browser/profile · kept with the project".into(),
            trust: "the project's CA (HEXE CA 1a2b3c4d), in this profile only (key pin)".into(),
            scope: "refused (3 include rules)".into(),
            extension: "Hexglass 0.1 · channel 127.0.0.1:41874".into(),
            warnings: vec!["/usr/bin/chromium is a launcher script".into()],
            argv: "/usr/bin/setpriv --pdeathsig KILL -- /usr/lib/chromium/chromium \
                   --user-data-dir=/p/browser/profile http://hexe/"
                .into(),
            grouped: hexe_core::browser::args::GroupedArgv {
                text: "/usr/bin/setpriv --pdeathsig KILL -- /usr/lib/chromium/chromium \
                       --user-data-dir=/p/browser/profile http://hexe/"
                    .into(),
                group: None,
            },
            user_extensions: vec![],
            user_loaded: 0,
            waiting: vec![],
        }
    }

    #[test]
    fn ids_are_namespaced_and_unbound_by_default() {
        let ids: Vec<_> = BrowserCmd::all().iter().map(|c| c.meta().0).collect();
        assert_eq!(
            ids,
            [
                "browser.launch",
                "browser.close",
                "browser.reset_profile",
                "browser.show",
                "browser.refused_hosts"
            ]
        );
    }

    #[test]
    fn the_dialog_shows_every_line_and_the_exact_argv() {
        let d = plan_dialog(&plan());
        assert_eq!(d.title, "Open HEXE's browser");
        assert_eq!(d.confirm, "Launch");
        assert!(d.review);
        assert!(d.message[0].starts_with("Browser   /usr/lib/chromium/chromium"));
        assert!(d
            .message
            .iter()
            .any(|l| l.starts_with("Outside scope   refused")));
        assert_eq!(d.command(), Some(plan().argv.as_str()));
        assert_eq!(
            d.message[5],
            "Extension Hexglass 0.1 · channel 127.0.0.1:41874"
        );
        assert_eq!(d.warn, Some(6));
        // No line when the engine sent none.
        let mut p = plan();
        p.extension.clear();
        assert_eq!(plan_dialog(&p).warn, Some(5));
    }

    /// QA-1773: the upstream-verification warning leads and is the one
    /// drawn in `warn`.
    #[test]
    fn the_unverified_upstream_warning_leads() {
        let mut p = plan();
        p.warnings
            .push(hexe_core::browser::launch::UPSTREAM_UNVERIFIED.to_owned());
        let d = plan_dialog(&p);
        assert_eq!(
            d.message[6],
            "! upstream certificates are not verified — errors will not show"
        );
        assert_eq!(d.warn, Some(6));
    }

    fn status() -> BrowserStatus {
        BrowserStatus {
            port: 41873,
            pid: 9,
            requests: 214,
            refused: 12,
            self_traffic: 2,
            hosts: vec![
                ("cdn.example".into(), Refusal::OutOfScope, 10),
                ("accounts.google.com".into(), Refusal::SelfTraffic, 2),
                ("10.0.0.5".into(), Refusal::OutOfScope, 3),
                ("127.0.0.1".into(), Refusal::OwnPort, 1),
            ],
            stderr: vec![],
            throwaway: false,
            upstream_unverified: false,
        }
    }

    #[test]
    fn notices_drive_the_strip() {
        let mut p = BrowserPanel::default();
        assert_eq!(p.strip(), None);
        p.on_notice(&BrowserNotice::Unavailable("No Chromium found · …".into()));
        assert_eq!(
            p.strip(),
            Some(Strip::Unavailable("No Chromium found · …".into()))
        );
        assert!(matches!(
            p.on_notice(&BrowserNotice::Planned(Box::new(plan()))),
            Reaction::Confirm(_)
        ));
        assert_eq!(p.strip(), None);
        p.on_notice(&BrowserNotice::Started {
            port: 41873,
            extensions: 0,
        });
        assert!(p.running());
        p.on_notice(&BrowserNotice::Status(Box::new(status())));
        assert_eq!(
            p.strip().unwrap().text(),
            "Browser · 127.0.0.1:41873 · 214 requests · 12 refused · most refused \
             cdn.example (10)"
        );
        assert!(matches!(
            p.on_notice(&BrowserNotice::Closed("closed".into())),
            Reaction::Toast(..)
        ));
        assert!(!p.running());
    }

    /// QA-1971: a failed browser's toast names the reason, escaped, as a
    /// warning.
    #[test]
    fn a_failed_browser_toast_names_the_reason_escaped() {
        let mut p = BrowserPanel::default();
        p.on_notice(&BrowserNotice::Status(Box::new(status())));
        match p.on_notice(&BrowserNotice::Closed(
            "exited with 1 · Missing X server\u{202e}".into(),
        )) {
            Reaction::Toast(text, level) => {
                assert!(text.starts_with("HEXE's browser exited with 1 · Missing X server"));
                assert!(!text.contains('\u{202e}'), "{text}");
                assert_eq!(level, crate::toast::ToastLevel::Warn);
            }
            _ => panic!("a toast"),
        }
    }

    /// UX should-fix: whole segments are shed, the most-refused host first,
    /// and the refused count stays.
    #[test]
    fn the_strip_sheds_whole_segments() {
        let mut p = BrowserPanel {
            upstream_explicit: true,
            ..BrowserPanel::default()
        };
        p.on_notice(&BrowserNotice::Status(Box::new(BrowserStatus {
            upstream_unverified: true,
            ..status()
        })));
        let Some(Strip::Running(segs)) = p.strip() else {
            panic!("running strip");
        };
        let texts = |cells| -> Vec<String> {
            Strip::fitting(&segs, cells)
                .iter()
                .map(|s| s.text.clone())
                .collect()
        };
        assert_eq!(texts(500).len(), 6);
        let at_80 = texts(60);
        assert!(
            !at_80.iter().any(|t| t.starts_with("most refused")),
            "{at_80:?}"
        );
        assert!(at_80.contains(&"12 refused".to_owned()));
        assert!(at_80
            .iter()
            .any(|t| t == "! upstream certificates not verified"));
        assert!(segs.iter().any(|s| s.warn && !s.muted));

        // Playtest B1 review: under the default (no key in the config) the
        // same line is a muted note, and it gives way before the address
        // and the request count instead of pushing them out.
        p.upstream_explicit = false;
        let Some(Strip::Running(segs)) = p.strip() else {
            panic!("running strip");
        };
        let note = segs
            .iter()
            .find(|s| s.text == "! upstream certificates not verified")
            .unwrap_or_else(|| panic!("{segs:?}"));
        assert!(note.muted && !note.warn);
        let at_80: Vec<String> = Strip::fitting(&segs, 60)
            .iter()
            .map(|s| s.text.clone())
            .collect();
        assert_eq!(
            at_80,
            ["Browser", "127.0.0.1:41873", "214 requests", "12 refused"]
        );
        assert_eq!(Strip::fitting(&segs, 500).len(), 6);
        assert_eq!(texts(20), ["Browser", "12 refused"]);
        assert_eq!(texts(1), ["Browser"]);
    }

    /// Item 8: the list rows, Add to scope only where scope helps, sorting.
    #[test]
    fn the_refused_list_offers_scope_only_where_it_helps() {
        use crate::menu::Entry;
        let mut p = BrowserPanel::default();
        assert!(p.refused_menu().is_none(), "no browser, no list");
        p.on_notice(&BrowserNotice::Status(Box::new(status())));
        let rows = p.refused_menu().unwrap();
        assert!(matches!(&rows[0], Entry::Header(h) if h.contains("most refused first")));
        let items: Vec<_> = rows
            .iter()
            .filter_map(|e| match e {
                Entry::Item(i) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(items[0].label, "cdn.example · 10");
        assert_eq!(items[0].tag, Some("out of scope"));
        assert!(items[0].disabled.is_none());
        assert_eq!(items[1].label, "10.0.0.5 · 3");
        assert_eq!(items[1].tag, Some("out of scope"));
        assert_eq!(items[2].label, "accounts.google.com · 2");
        assert_eq!(items[2].disabled, Some("self-traffic · always refused"));
        assert_eq!(items[3].disabled, Some("HEXE's own port · always refused"));
        assert_eq!(p.refused_to_add(0), Ok("cdn.example".to_owned()));
        assert_eq!(p.refused_to_add(1), Ok("10.0.0.5".to_owned()));
        assert!(p
            .refused_to_add(2)
            .unwrap_err()
            .contains("send it from Recast"));
        assert!(p
            .refused_to_add(3)
            .unwrap_err()
            .contains("whatever the scope says"));
        assert!(p.refused_to_add(9).is_err());
        assert_eq!(
            items.last().map(|i| i.action.clone()),
            Some(Action::Browser(BrowserCmd::SortRefused))
        );
        p.sort = RefusedSort::Name;
        p.refused_menu().unwrap();
        assert_eq!(p.listed[0].0, "10.0.0.5");
        assert_eq!(p.refused_to_add(0), Ok("10.0.0.5".to_owned()));
    }
}
