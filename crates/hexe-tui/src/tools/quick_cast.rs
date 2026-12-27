//! The fuzz menu (QC1, unified in QC2): **one builder, [`menu`], for both
//! entry points** — the insertion-mode dropdown on a discovered point
//! ([`At::Point`]) and the Quick Cast menu on a manual selection
//! ([`At::Selection`]). Both read the same, top to bottom (QC2 review U4):
//! `Saved Casts` and the Cast rows (the first is Enter's default), the
//! "new" rows (`New Cast from file…`, `New Cast…`, `Ask Apprentice…`),
//! then the matching checks folded under one `Checks for <context> · N ▸`
//! row. Cast rows run [`Action::QuickCastRun`] with the cast's id against
//! the [`QuickCastSource`] the app captured when the menu opened; this
//! module only builds rows and titles.

use hexe_core::cast::{Cast, CastRegistry};
use hexe_core::insertion::InsertionPoint;
use hexe_core::net::Target;
use hexe_core::ritual::PayloadCount;
use hexe_core::scanner::Check;

use super::insertion::InsertionCmd;
use super::QuickCastSource;
use crate::action::Action;
use crate::menu::{Entry, Item, Menu, Submenu};

/// Longest selection preview in the menu title, in characters.
const PREVIEW_CHARS: usize = 24;
/// Longest title before the preview is cut further (the host never is):
/// with its border and padding it fits an 80-column screen.
const TITLE_CELLS: usize = 72;
/// Longest cast name in a row, in characters.
const NAME_CHARS: usize = 40;
/// Longest check name in a row before it is cut.
const MAX_CHECK_LABEL: usize = 40;
/// Most rows the menu's body shows at once (more scroll), so its title and
/// footer always show (QC2 review U3).
pub const MAX_ROWS: u16 = 14;
/// The header over the Cast rows.
pub const CASTS_HEADER: &str = "Saved Casts";
/// The checks row's label when none matches the selection's context
/// (P0.1: every loaded check).
pub const ANY_HEADER: &str = "Any check (no context match)";
/// Why a `wrap` cast cannot fire at a caret.
pub const NEEDS_SELECTION: &str = super::QUICK_CAST_NEEDS_SELECTION;
/// The Quick Cast menu's Apprentice row (QC4).
pub const ASK_LABEL: &str = "Ask Apprentice…";
/// The menu's footer: picking a row fires it, scope-checked (UX).
pub const FOOTER: &str = "Enter starts at once · scope checked";
/// Why the Ritual-run rows are disabled at an append point (SC4 §5.4).
pub const APPEND_BLOCKED: &str = "ritual has no append point yet";
/// The cue on a check row whose scan hints hold at the point (SC8.a): the
/// word itself, so it reads in 16 colours and without colour.
pub const SUGGESTED: &str = "suggested";
/// The prefix of a check row shown flat (the tutorial's dropdown).
const SCAN_PREFIX: &str = "Quick scan for ";

/// What the fuzz menu is built for.
#[derive(Debug, Clone, Copy)]
pub enum At<'a> {
    /// A point insertion mode discovered (the `F9` dropdown), and where its
    /// pane's request goes (`None`: no target, Cast rows disabled).
    Point {
        /// The hot point.
        point: &'a InsertionPoint,
        /// The pane's target.
        target: Option<&'a Target>,
    },
    /// A manual selection (or caret) Quick Cast captured.
    Selection(&'a QuickCastSource),
}

/// Why `Ask Apprentice…` cannot run now: the short reason (Enter on the row
/// says it in full) and, when there is one, the row's text with the fix
/// and its live key (`off · Alt+Shift+A opens it`, U7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskBlocked {
    /// The short reason (`the Apprentice is off`).
    pub why: &'static str,
    /// What the row draws instead, if anything.
    pub note: Option<String>,
}

/// The one fuzz-menu builder, nothing selected. `checks` are the checks
/// matching the point (the engine join, intrusive gating applied): for a
/// selection, those matching its classified context, or (`any`) every
/// loaded check when none matches (P0.1: a free selection still scans).
/// `casts_dir` is the user's casts folder as shown (home as `~`); `ask` is
/// why `Ask Apprentice…` cannot run now (`None` when it can).
///
/// Both entry points: `Saved Casts` + Cast rows, the "new" rows, then the
/// checks under one `Checks for <context> · N ▸` submenu (without the
/// `Quick scan for` prefix: the row says it). Titled with what fires where
/// (a point: `<taxonomy> · N checks match`), footed `Enter starts at once ·
/// scope checked`, its body capped at [`MAX_ROWS`].
///
/// `flat` (the tutorial's Scan step, whose callout keeps the room at 80×24
/// and whose steps name a check row): a point's dropdown keeps its checks
/// flat at the top as `Quick scan for …` rows and nothing else.
/// The payload-shape note at a point whose payload is not a value
/// (insertion-structural.md §5.5, UX should-fix 5): a muted line under the
/// checks' section header. Only `header.append` has one today.
pub const HEADER_LINE_NOTE: &str = "payload is a whole header line";

/// The muted payload-shape row for `point`, if its payload has a shape.
/// A layered point's names its layers (SC7 §4.2): the user must know the
/// payload is encoded for them, not typed encoded.
fn shape_note(point: &InsertionPoint) -> Option<Entry> {
    if super::insertion::inside::is_layered(point) {
        return Some(Entry::Header(format!(
            "payload goes inside {}",
            super::insertion::inside::layers_text(point, false)
        )));
    }
    matches!(point.context, hexe_core::insertion::Context::HeaderAppend)
        .then(|| Entry::Header(HEADER_LINE_NOTE.to_owned()))
}

/// The Quick Cast menu's last row (TX-T9).
pub const RECIPE_LABEL: &str = "Transmute with recipe…";

pub fn menu(
    at: At<'_>,
    checks: &[Check],
    any: bool,
    casts: &CastRegistry,
    casts_dir: &str,
    ask: Option<&AskBlocked>,
    flat: bool,
) -> Menu {
    let mut entries: Vec<Entry> = Vec::new();
    let (caret, blocked, label) = match at {
        At::Point { point, target } => (
            point.span.is_empty(),
            // SC4 §5.4: a Cast runs through Ritual, which cannot place an
            // append point yet; its rows say so instead of firing.
            if super::insertion::structural::is_append_point(point) {
                Some(APPEND_BLOCKED)
            } else {
                target.is_none().then_some("no target")
            },
            point.context.taxonomy(),
        ),
        At::Selection(source) => (
            source.span.is_empty(),
            None,
            InsertionPoint::from_selection(&source.message, source.span)
                .map(|p| p.context.taxonomy())
                .unwrap_or_default(),
        ),
    };
    let point = matches!(at, At::Point { .. });
    let shape = match at {
        At::Point { point, .. } => shape_note(point),
        At::Selection(_) => None,
    };
    if let (At::Point { point, .. }, true) = (at, flat) {
        entries.extend(shape.clone());
        // No cue here: the prefixed rows have no room for it at 80×24.
        entries.extend(check_rows(checks, SCAN_PREFIX, None, |i, _| {
            Action::InsertionScan { check: i }
        }));
        if checks.is_empty() {
            entries.push(no_checks());
        }
        let mut menu = Menu::new(entries);
        menu.title = Some(point_title(point, checks.len()));
        return menu;
    }
    entries.push(Entry::Header(CASTS_HEADER.to_owned()));
    if casts.is_empty() {
        entries.push(Entry::Item(
            Item::new(Action::QuickCast)
                .label(format!("No saved Casts — add TOML to {casts_dir}"))
                .enabled_if(false, "none loaded"),
        ));
    }
    entries.extend(cast_rows(casts, caret, blocked));
    entries.push(Entry::Separator);
    let new_row = |action: Action, label: &str| {
        let mut item = Item::new(action).label(label);
        if let Some(why) = blocked {
            item = item.enabled_if(false, why);
        }
        Entry::Item(item)
    };
    entries.push(new_row(Action::QuickCastFromFile, "New Cast from file…"));
    entries.push(new_row(Action::QuickCastNew, "New Cast…"));
    // QC4: never a dead row — a blocked ask names why (and the fix), and
    // Enter on it says it in full.
    let mut asking = Item::new(Action::QuickCastAsk).label(ASK_LABEL);
    if let Some(why) = blocked {
        asking = asking.enabled_if(false, why);
    } else if let Some(b) = ask {
        asking = asking.disabled_explained(b.why);
        if let Some(note) = &b.note {
            asking = asking.note(note.clone());
        }
    }
    entries.push(Entry::Item(asking));
    if !checks.is_empty() {
        let rows = match at {
            At::Point { point, .. } => {
                let mut rows: Vec<Entry> = shape.into_iter().collect();
                rows.extend(check_rows(checks, "", Some(point), |i, _| {
                    Action::InsertionScan { check: i }
                }));
                rows
            }
            At::Selection(source) => {
                // `any`: the list is every loaded check, in no hint order.
                let classified = (!any)
                    .then(|| InsertionPoint::from_selection(&source.message, source.span).ok())
                    .flatten();
                check_rows(checks, "", classified.as_ref(), |_, c| {
                    Action::QuickCastScan {
                        check: c.id().to_owned(),
                    }
                })
            }
        };
        let head = if any && !point {
            ANY_HEADER.to_owned()
        } else {
            format!("Checks for {label}")
        };
        entries.push(Entry::Separator);
        entries.push(Entry::Submenu(Submenu::new(
            format!("{head} · {}", checks.len()),
            rows,
        )));
    } else if point {
        entries.push(Entry::Separator);
        // SC7 §4.3: a layered point's no-match still names its layers.
        if let At::Point { point, .. } = at {
            if super::insertion::inside::is_layered(point) {
                entries.extend(shape_note(point));
            }
        }
        entries.push(no_checks());
    }
    // TX-T9: a saved recipe over the selection, previewed before anything
    // is replaced (the selection verb `transmuter.recipe.on_selection`).
    if !point {
        entries.push(Entry::Separator);
        entries.push(Entry::Item(
            Item::new(crate::verbs::Verb::Recipe.action()).label(RECIPE_LABEL),
        ));
    }
    let mut menu = Menu::new(entries);
    menu.title = Some(match at {
        At::Point { point, .. } => point_title(point, checks.len()),
        At::Selection(source) => title(source),
    });
    menu.footer = Some(FOOTER.to_owned());
    menu.max_rows = Some(MAX_ROWS);
    menu
}

/// A point's title: its context and how many checks match it (UX 6/7):
/// `param.value · 3 checks match`.
fn point_title(point: &InsertionPoint, checks: usize) -> String {
    let count = match checks {
        0 => "no checks match".to_owned(),
        1 => "1 check matches".to_owned(),
        n => format!("{n} checks match"),
    };
    format!("{} · {count}", point.context.taxonomy())
}

/// The disabled row closing a structural point's checks (SC4 §5.3): how
/// many intrusive checks match but are off in Settings. Activating it opens
/// Settings › Scanner, where `Intrusive checks` is (UX should-fix 6).
pub fn intrusive_hidden_row(n: usize) -> Entry {
    Entry::Item(
        Item::new(Action::Settings(crate::action::SettingsCmd::OpenSection(
            crate::config::schema::SectionId::Scanner,
        )))
        .label(format!("+ {n} intrusive"))
        .disabled_explained("off in Settings"),
    )
}

/// The label of the dropdown's row when no check matches the point.
const NO_CHECKS_LABEL: &str = "No checks match";

/// The label of the row that stands in for the checks while `[scanner]
/// active_checks` is off (FIRSTRUN).
pub const ACTIVE_OFF_LABEL: &str = "Active checks are off";

/// The row a checks menu shows while active checks are off: it says so and
/// where to turn them on; activating it opens "Your setup".
pub fn active_off_row() -> Entry {
    Entry::Item(
        Item::new(Action::Setup(crate::setup::SetupCmd::Open))
            .label(ACTIVE_OFF_LABEL)
            .disabled_explained("Your setup turns them on"),
    )
}

/// Puts [`active_off_row`] into `menu` in place of its "No checks match"
/// row (wrong while every check is held back), or at its end.
pub fn mark_active_off(menu: &mut Menu) {
    if !menu.replace_row(NO_CHECKS_LABEL, active_off_row()) {
        menu.append(vec![Entry::Separator, active_off_row()]);
    }
}

/// The dropdown's row when no check matches the point. The reason is the
/// right-column explanation; the label stays short so neither is truncated
/// at a narrow menu width (QA-1155). The context is named in the title.
fn no_checks() -> Entry {
    Entry::Item(
        Item::new(Action::Insertion(InsertionCmd::Open))
            .label(NO_CHECKS_LABEL)
            .disabled_explained("no check's contexts match this point"),
    )
}

/// One row per saved Cast; `caret` disables the ones that need bytes,
/// `blocked` (a reason) all of them.
fn cast_rows(casts: &CastRegistry, caret: bool, blocked: Option<&'static str>) -> Vec<Entry> {
    casts
        .list()
        .iter()
        .map(|cast| {
            let mut item = Item::new(Action::QuickCastRun {
                cast: cast.id().to_owned(),
            })
            .label(row_label(cast))
            // A row fires requests: a typed letter only highlights it.
            .starts_tool();
            if let Some(why) = blocked {
                item = item.enabled_if(false, why);
            }
            Entry::Item(item.enabled_if(!caret || cast.allows_caret(), NEEDS_SELECTION))
        })
        .collect()
}

/// `<prefix><name>` check rows, severity-tagged, each running `action`.
/// A check whose scan hints hold at `hints` (the point the list is for)
/// carries the [`SUGGESTED`] cue (SC8.a).
fn check_rows(
    checks: &[Check],
    prefix: &str,
    hints: Option<&InsertionPoint>,
    action: impl Fn(usize, &Check) -> Action,
) -> Vec<Entry> {
    checks
        .iter()
        .enumerate()
        .map(|(i, check)| {
            let mut item = Item::new(action(i, check));
            if hints.is_some_and(|p| check.hinted(p)) {
                item = item.cue(SUGGESTED);
            }
            Entry::Item(
                item
                    // SC5 §2.1: a trailing `…` says a params form follows.
                    .label(format!(
                        "{prefix}{}{}",
                        fit_label(check.name()),
                        if check.params().is_empty() { "" } else { "…" }
                    ))
                    // SC4 §5.3: an intrusive check (offered only while
                    // `[scanner] intrusive_checks` is on) is marked as one,
                    // in the house `! intrusive` tag; running it asks first.
                    .tag(if check.is_intrusive() {
                        "! intrusive"
                    } else {
                        severity_tag(check.severity())
                    })
                    // As a Cast's row: a typed letter only highlights it.
                    .starts_tool(),
            )
        })
        .collect()
}

/// The right-column severity tag for a check row.
fn severity_tag(sev: hexe_core::findings::Severity) -> &'static str {
    use hexe_core::findings::Severity::*;
    match sev {
        Critical => "crit",
        High => "high",
        Medium => "med",
        Low => "low",
        Info | None => "info",
    }
}

/// Cuts a check name to [`MAX_CHECK_LABEL`] columns (escaped).
fn fit_label(name: &str) -> String {
    let name = crate::tools::proxy::columns::clean(name);
    if name.chars().count() <= MAX_CHECK_LABEL {
        name
    } else {
        let mut s: String = name.chars().take(MAX_CHECK_LABEL - 1).collect();
        s.push('…');
        s
    }
}

/// `Byte range %00–%ff · 256 requests`.
fn row_label(cast: &Cast) -> String {
    let name: String = crate::tools::proxy::columns::clean(cast.name())
        .chars()
        .take(NAME_CHARS)
        .collect();
    format!("{name} · {}", count_label(cast.request_count()))
}

/// `256 requests`, `1 request`, `≤ 3 requests`, `wordlist`.
pub fn count_label(count: PayloadCount) -> String {
    match count {
        PayloadCount::Exact(n) => super::ritual::setup::plural(n, "request"),
        PayloadCount::AtMost(n) => format!("≤ {}", super::ritual::setup::plural(n, "request")),
        PayloadCount::Unknown => "wordlist".to_owned(),
    }
}

/// `Quick Cast · 3 bytes: abc → a.test`, or `Quick Cast · inserts at the
/// caret → a.test:8443`: what fires and where. A long preview is cut first,
/// never the host.
pub fn title(source: &QuickCastSource) -> String {
    let to = format!(" → {}", host_label(&source.target));
    let bytes = source.span.get(source.message.as_bytes()).unwrap_or(&[]);
    if bytes.is_empty() {
        return format!("Quick Cast · inserts at the caret{to}");
    }
    let n = bytes.len();
    let unit = if n == 1 { "byte" } else { "bytes" };
    let head = format!("Quick Cast · {n} {unit}: ");
    let used = head.chars().count() + to.chars().count();
    let room = TITLE_CELLS.saturating_sub(used).clamp(4, PREVIEW_CHARS);
    format!("{head}{}{to}", preview(bytes, room))
}

/// `host`, or `host:port` off the scheme's default port; an IPv6 literal
/// bracketed. Escaped (a hostile Host header cannot draw).
pub fn host_label(target: &hexe_core::net::Target) -> String {
    let host = crate::tools::proxy::columns::clean(&target.host);
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    if target.port == target.scheme.default_port() {
        host
    } else {
        format!("{host}:{}", target.port)
    }
}

/// `bytes` escaped for the title: printable ASCII as is, `\r`/`\n`/`\t`,
/// every other byte (UTF-8 included, so no bidi or zero-width spoofing) as
/// `\xNN`; cut to `max` characters with `…`.
pub fn preview(bytes: &[u8], max: usize) -> String {
    let mut out = String::new();
    for &b in bytes {
        let piece = match b {
            b'\r' => "\\r".to_owned(),
            b'\n' => "\\n".to_owned(),
            b'\t' => "\\t".to_owned(),
            b'\\' => "\\\\".to_owned(),
            0x20..=0x7e => char::from(b).to_string(),
            _ => format!("\\x{b:02x}"),
        };
        if out.chars().count() + piece.chars().count() > max {
            out.push('…');
            return out;
        }
        out.push_str(&piece);
    }
    out
}

#[cfg(test)]
#[path = "quick_cast_tests.rs"]
mod flow_tests;

#[cfg(test)]
#[path = "quick_cast_qc2_tests.rs"]
mod qc2_flow_tests;

#[cfg(test)]
#[path = "quick_cast_qc4_tests.rs"]
mod qc4_flow_tests;

#[cfg(test)]
#[path = "quick_cast_sc8_tests.rs"]
mod sc8_hint_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::http::{HttpMessage, Span};
    use hexe_core::net::{Scheme, Target};

    fn source(raw: &[u8], span: Span) -> QuickCastSource {
        QuickCastSource {
            message: HttpMessage::request(raw.to_vec()),
            span,
            target: Target::new(Scheme::Http, "example.test", 80),
            point: None,
            base_row: None,
        }
    }

    #[test]
    fn the_title_previews_the_selection_escaped_and_cut() {
        let s = source(b"GET /?q=abc HTTP/1.1\r\n\r\n", Span::new(8, 11));
        assert_eq!(title(&s), "Quick Cast · 3 bytes: abc → example.test");
        let s = source(
            b"GET /?q=\x1b[2J\xe2\x80\xae HTTP/1.1\r\n\r\n",
            Span::new(8, 15),
        );
        assert_eq!(
            title(&s),
            "Quick Cast · 7 bytes: \\x1b[2J\\xe2\\x80\\xae → example.test"
        );
        let long = b"GET /?q=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa HTTP/1.1\r\n\r\n";
        let s = source(long, Span::new(8, 44));
        assert!(
            title(&s).ends_with("aaaaaaaaaaaaaaaaaaaaaaaa… → example.test"),
            "{}",
            title(&s)
        );
        let s = source(b"GET / HTTP/1.1\r\n\r\n", Span::empty(4));
        assert_eq!(
            title(&s),
            "Quick Cast · inserts at the caret → example.test"
        );
        // A long host is never cut; the preview gives way first.
        let mut s = source(long, Span::new(8, 44));
        s.target = Target::new(Scheme::Https, "h".repeat(60), 8443);
        let t = title(&s);
        assert!(t.ends_with(&format!(" → {}:8443", "h".repeat(60))), "{t}");
        assert!(t.contains("36 bytes: aaaa…"), "{t}");
    }

    /// P0.1 review (main's `the_quick_cast_menu_leads_with_what_it_does`,
    /// carried onto the one fuzz menu when main was merged in): the menu
    /// leads with a muted header saying what its rows are, never selected.
    #[test]
    fn the_menu_leads_with_a_header_that_is_never_selected() {
        let reg = CastRegistry::builtin().unwrap();
        let s = source(b"GET /?q=abc HTTP/1.1\r\n\r\n", Span::new(8, 11));
        let mut m = menu(At::Selection(&s), &[], false, &reg, "", None, false);
        assert_eq!(m.entries()[0], Entry::Header(CASTS_HEADER.to_owned()));
        m.select_first();
        assert!(matches!(
            m.selected_action(),
            Some(Action::QuickCastRun { .. })
        ));
    }

    /// The check rows under a menu's `Checks for … ▸` row, and that row.
    fn checks_row(m: &Menu) -> (usize, &Submenu) {
        m.entries()
            .iter()
            .enumerate()
            .find_map(|(i, e)| match e {
                Entry::Submenu(s) => Some((i, s)),
                _ => None,
            })
            .expect("a checks row")
    }

    /// QC2 review U4: one builder, one order for both entry points —
    /// `Saved Casts`, the Cast rows, the "new" rows, then the checks under
    /// one `Checks for <context> · N ▸` row (no `Quick scan for` prefix).
    #[test]
    fn the_builder_puts_casts_first_and_folds_the_checks_in_both_entry_points() {
        let checks: Vec<Check> = hexe_core::scanner::CheckRegistry::builtin()
            .unwrap()
            .all()
            .iter()
            .take(2)
            .cloned()
            .collect();
        let reg = CastRegistry::builtin().unwrap();
        let s = source(b"GET /?q=abc HTTP/1.1\r\n\r\n", Span::new(8, 11));
        let point = InsertionPoint::from_selection(&s.message, s.span).unwrap();
        let target = s.target.clone();
        let at_point = At::Point {
            point: &point,
            target: Some(&target),
        };
        for at in [At::Selection(&s), at_point] {
            let m = menu(at, &checks, false, &reg, "", None, false);
            let e = m.entries();
            assert_eq!(e[0], Entry::Header(CASTS_HEADER.to_owned()));
            assert!(matches!(&e[1], Entry::Item(i)
                if matches!(i.action, Action::QuickCastRun { .. })));
            let after = 1 + reg.len();
            assert_eq!(e[after], Entry::Separator);
            assert_eq!(e[after + 1].label(), "New Cast from file…");
            assert_eq!(e[after + 2].label(), "New Cast…");
            assert_eq!(e[after + 3].label(), ASK_LABEL);
            let (at_row, sub) = checks_row(&m);
            assert_eq!(at_row, after + 5, "after a separator");
            // TX-T9: a selection's menu ends with Transmute with recipe…
            // after a separator; the insertion dropdown's checks are last.
            let selection = matches!(at, At::Selection(_));
            assert_eq!(e.len(), after + if selection { 8 } else { 6 });
            if selection {
                assert_eq!(e[after + 7].label(), RECIPE_LABEL);
            }
            assert_eq!(sub.label, "Checks for param.value · 2");
            assert_eq!(sub.entries.len(), 2);
            assert!(sub
                .entries
                .iter()
                .all(|r| !r.label().starts_with("Quick scan for ")));
            // QA-MENU-3: a letter lights a check, it never starts one.
            assert!(sub
                .entries
                .iter()
                .all(|r| matches!(r, Entry::Item(i) if i.starts_tool)));
            assert_eq!(m.footer.as_deref(), Some(FOOTER));
            assert_eq!(m.max_rows, Some(MAX_ROWS));
        }
        // The rows run what each entry point runs.
        let m = menu(At::Selection(&s), &checks, false, &reg, "", None, false);
        assert!(matches!(&checks_row(&m).1.entries[0], Entry::Item(i)
            if matches!(i.action, Action::QuickCastScan { .. })));
        let m = menu(at_point, &checks, false, &reg, "", None, false);
        assert!(matches!(&checks_row(&m).1.entries[0], Entry::Item(i)
            if i.action == Action::InsertionScan { check: 0 }));
        assert_eq!(m.title.as_deref(), Some("param.value · 2 checks match"));
        // Every loaded check (no context match) says so.
        let m = menu(At::Selection(&s), &checks, true, &reg, "", None, false);
        assert_eq!(checks_row(&m).1.label, format!("{ANY_HEADER} · 2"));
        // The tutorial's dropdown: the checks flat, as before, nothing else.
        let m = menu(at_point, &checks, false, &reg, "", None, true);
        assert!(matches!(&m.entries()[0], Entry::Item(i)
            if i.action == Action::InsertionScan { check: 0 }
                && i.label.starts_with("Quick scan for ")));
        assert_eq!(m.entries().len(), 2);
        // No target: the Cast and "new" rows say so.
        let m = menu(
            At::Point {
                point: &point,
                target: None,
            },
            &checks,
            false,
            &reg,
            "",
            None,
            false,
        );
        let first_cast = m
            .item(&Action::QuickCastRun {
                cast: "bytes-00-ff".into(),
            })
            .unwrap();
        assert_eq!(first_cast.disabled, Some("no target"));
        assert_eq!(
            m.item(&Action::QuickCastNew).unwrap().disabled,
            Some("no target")
        );
    }

    #[test]
    fn an_empty_registry_teaches_where_casts_go() {
        let s = source(b"GET /?q=abc HTTP/1.1\r\n\r\n", Span::new(8, 11));
        let m = menu(
            At::Selection(&s),
            &[],
            false,
            &CastRegistry::new(),
            "~/.config/hexe/casts",
            None,
            false,
        );
        assert_eq!(m.entries()[0], Entry::Header(CASTS_HEADER.to_owned()));
        assert_eq!(
            m.entries()[1].label(),
            "No saved Casts — add TOML to ~/.config/hexe/casts"
        );
        assert!(!m.entries()[1].enabled());
    }

    #[test]
    fn rows_name_the_count_and_wrap_needs_a_selection() {
        let mut reg = CastRegistry::builtin().unwrap();
        let wrap = Cast::from_toml(
            b"[cast]\nid = \"w\"\nname = \"Wrap\"\ninsert = \"wrap\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"'\"]\n",
        )
        .unwrap();
        reg.push(wrap);
        let caret = source(b"GET / HTTP/1.1\r\n\r\n", Span::empty(4));
        let off = AskBlocked {
            why: "the Apprentice is off",
            note: Some("off · Alt+Shift+A opens it".to_owned()),
        };
        let m = menu(
            At::Selection(&caret),
            &[],
            false,
            &reg,
            "~/.config/hexe/casts",
            Some(&off),
            false,
        );
        assert_eq!(m.footer.as_deref(), Some(FOOTER));
        let first = match &m.entries()[1] {
            Entry::Item(i) => i,
            other => panic!("{other:?}"),
        };
        assert_eq!(first.label, "Byte range %00–%ff · 256 requests");
        assert_eq!(
            first.action,
            Action::QuickCastRun {
                cast: "bytes-00-ff".into()
            }
        );
        assert!(first.disabled.is_none());
        let wrap = m.item(&Action::QuickCastRun { cast: "w".into() }).unwrap();
        assert_eq!(wrap.disabled, Some(NEEDS_SELECTION));
        // With no checks the "new" rows close the menu, after a separator;
        // the Apprentice row is last and, when blocked, says why and the
        // fix (U7) but stays reachable.
        // TX-T9: then a separator and Transmute with recipe….
        let n = m.entries().len() - 2;
        assert_eq!(m.entries()[n + 1].label(), RECIPE_LABEL);
        assert_eq!(m.entries()[n - 3].label(), "New Cast from file…");
        assert_eq!(m.entries()[n - 2].label(), "New Cast…");
        assert_eq!(m.entries()[n - 4], Entry::Separator);
        let ask = m.item(&Action::QuickCastAsk).unwrap();
        assert_eq!(ask.label, ASK_LABEL);
        assert_eq!(ask.disabled, Some("the Apprentice is off"));
        assert_eq!(ask.note.as_deref(), Some("off · Alt+Shift+A opens it"));
        assert!(m.entries()[n - 1].selectable());
        assert_eq!(count_label(PayloadCount::Exact(1)), "1 request");
        assert_eq!(count_label(PayloadCount::Exact(1000)), "1,000 requests");
        assert_eq!(count_label(PayloadCount::Unknown), "wordlist");
    }
}
