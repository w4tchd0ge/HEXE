//! The context line's give-way order (L7): each step in turn, whole units
//! only, the count never drops; Recast's target never drops.

use super::*;
use crate::action::InterceptCmd;
use crate::shell::lens::{Lens, LensView};

fn theme() -> Theme {
    Theme::default().with_shell(crate::shell::Shell::Lens)
}

/// Traffic › proxy with an idle prompt, two crumbs, six chips and a count.
fn traffic() -> ContextLine<'static> {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::Proxy));
    line.crumbs = vec![
        Crumb {
            text: "127.0.0.1:9000".into(),
            action: None,
        },
        Crumb {
            text: "GET".into(),
            action: None,
        },
    ];
    line.filter = Some(FilterSlot::Idle { key: "/".into() });
    line.chips = ["2xx", "3xx", "4xx", "5xx", "static", "scope"]
        .iter()
        .map(|l| QuickChip::filter(*l, false, Action::Search))
        .collect();
    line.count = Some(Count::of(20, "flows"));
    line
}

/// What is drawn at `w` cells.
fn at(line: &ContextLine, w: u16) -> String {
    text(line, w, &theme())
}

/// The whitespace-separated words of `s`.
fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn everything_fits_when_wide() {
    let s = at(&traffic(), 120);
    for w in [
        "Traffic",
        "all",
        "proxy",
        "sockets",
        "127.0.0.1:9000",
        "GET",
        "/",
        "filter…",
        "2xx",
        "static",
        "scope",
        "20",
        "flows",
    ] {
        assert!(words(&s).iter().any(|x| x == w), "{w} missing: {s}");
    }
    // The count sits at the right edge, one blank cell in.
    assert!(s.ends_with("20 flows"), "{s}");
    assert_eq!(crate::ui::width(&s), 119, "{s}");
}

/// Narrowing one cell at a time drops whole units in the L7 order, and the
/// count never drops.
#[test]
fn give_way_runs_in_order_with_whole_units() {
    let line = traffic();
    let all = ["2xx", "3xx", "4xx", "5xx", "static", "scope"];
    let known = [
        "Traffic",
        "▾",
        "all",
        "proxy",
        "sockets",
        "127.0.0.1:9000",
        "·",
        "GET",
        "/",
        "filter…",
        "20",
        "flows",
    ];
    // The widest width at which each thing is gone.
    let mut gone: std::collections::HashMap<&str, u16> = std::collections::HashMap::new();
    for w in (20..=120u16).rev() {
        let s = at(&line, w);
        let ws = words(&s);
        assert!(crate::ui::width(&s) <= w, "{w}: {s}");
        // Never half a word: every drawn word is one of the line's words.
        for x in &ws {
            assert!(
                known.contains(&x.as_str()) || all.contains(&x.as_str()),
                "{w}: half a word {x:?} in {s}"
            );
        }
        assert!(ws.iter().any(|x| x == "20"), "{w}: the count dropped: {s}");
        assert!(
            ws.iter().any(|x| x == "Traffic"),
            "{w}: the chip dropped: {s}"
        );
        for name in all.iter().copied().chain([
            "flows",
            "filter…",
            "GET",
            "127.0.0.1:9000",
            "all",
            "sockets",
        ]) {
            if !ws.iter().any(|x| x == name) {
                gone.entry(name).or_insert(w);
            }
        }
    }
    let g = |n: &str| gone.get(n).copied().unwrap_or(0);
    // UX-02-04 (ux-loop iter 2): 1. the suffix, 2. the switcher collapses
    // (the other views go, mock 3), 3. crumbs rightmost first, 4. the idle
    // prompt down to its key, 5. the chips rightmost first (controls
    // outlast decoration).
    assert!(g("flows") > g("all"), "{gone:?}");
    assert_eq!(g("all"), g("sockets"), "the switcher collapses as one");
    assert!(g("all") > g("GET"), "{gone:?}");
    assert!(
        g("GET") > g("127.0.0.1:9000") && g("127.0.0.1:9000") > g("filter…"),
        "{gone:?}"
    );
    // (The fixture's `static` `scope` are plain chips: rightmost first.)
    assert!(g("filter…") > g("scope"), "{gone:?}");
    assert!(
        g("scope") > g("static") && g("static") > g("5xx"),
        "{gone:?}"
    );
    assert!(g("5xx") > g("4xx") && g("4xx") > g("3xx") && g("3xx") > g("2xx"));
    // Collapsed, the active view stays (and opens the view menu).
    let narrow = at(&line, 24);
    assert!(narrow.contains("proxy"), "{narrow}");
}

#[test]
fn each_step_is_one_plan_change() {
    let line = traffic();
    let th = theme();
    let wide = fit(&line, 200, &th);
    assert_eq!(wide, Plan::full(&line));
    let full_w = build(&line, &wide, 200, &th).width();
    // One cell short: only the suffix goes.
    let p = fit(&line, full_w - 1, &th);
    assert!(!p.noun && p.chips_dropped == 0 && p.prompt, "{p:?}");
    assert_eq!(p.switch, Mode::Full);
    // Then the inactive views, before any chip.
    let p = fit(&line, full_w - 12, &th);
    assert_eq!(p.switch, Mode::Active, "{p:?}");
    assert!(p.roomy && p.chips_dropped == 0, "{p:?}");
    // Then the gaps narrow, then the crumbs go before any chip (UX-02-04).
    let collapsed = build(&line, &Plan { noun: false, ..p }, 200, &th).width();
    let p = fit(&line, collapsed - 1, &th);
    assert!(!p.roomy && p.chips_dropped == 0, "{p:?}");
    let p = fit(&line, collapsed - 3, &th);
    assert!(
        p.crumbs < line.crumbs.len() && p.chips_dropped == 0 && p.prompt,
        "{p:?}"
    );
}

/// Mock 3 (brief, 80×24), cell for cell: the active view only, the crumb
/// after ` · `, three cells between groups and two after the status
/// chips; nothing dropped but the ` flows` suffix.
#[test]
fn eighty_columns_match_mock_3() {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::All));
    line.crumbs = vec![Crumb {
        text: "127.0.0.1:9000".into(),
        action: None,
    }];
    line.filter = Some(FilterSlot::Idle { key: "/".into() });
    line.chips = ["2xx", "3xx", "4xx", "5xx", "static", "scope"]
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let c = QuickChip::filter(*l, false, Action::Search);
            if i == 4 {
                c.grouped()
            } else {
                c
            }
        })
        .collect();
    line.count = Some(Count::of(20, "flows"));
    assert_eq!(
        at(&line, 80),
        " Traffic ▾ all ▾ · 127.0.0.1:9000  / filter…  2xx 3xx 4xx 5xx  static scope  20"
    );
    // The `proxy` view is two cells longer: the folded crumb goes before
    // any chip (UX-02-04), and the suffix takes the room back.
    line.switcher = ContextLine::lens(Lens::Traffic, Some(LensView::Proxy)).switcher;
    assert_eq!(
        at(&line, 80),
        " Traffic ▾ proxy ▾   / filter…         2xx 3xx 4xx 5xx  static scope   20 flows"
    );
}

/// L7 item 3: a ` · ` (in `border`) parts the view switcher from the first
/// crumb in every colour mode, so the crumb never reads as a fourth view;
/// with no switcher there is none.
#[test]
fn a_separator_parts_the_views_from_the_first_crumb() {
    let line = traffic();
    use crate::theme::{Depth, Variant};
    for depth in [Depth::None, Depth::C16, Depth::TrueColor] {
        let th = Theme::builtin(Variant::Dark, depth).with_shell(crate::shell::Shell::Lens);
        let s = text(&line, 200, &th);
        assert!(
            s.contains("sockets · 127.0.0.1:9000 · GET"),
            "{depth:?}: {s}"
        );
        // Collapsed to the active view, the separator stays (the crumbs
        // give way before the chips at 80 now, UX-02-04).
        let s = text(&line, 100, &th);
        assert!(s.contains("proxy ▾ · 127.0.0.1:9000"), "{depth:?}: {s}");
    }
    let mut held = ContextLine::chip("Held");
    held.crumbs = vec![Crumb {
        text: "proxy 127.0.0.1:8080".into(),
        action: None,
    }];
    assert_eq!(at(&held, 60), " Held ▾ proxy 127.0.0.1:8080");
    // The separator is not part of the crumb's hit region or anchor.
    let mut buf = Buffer::empty(Rect::new(0, 0, 200, 1));
    let mut hits = HitMap::new();
    let mut line = traffic();
    line.crumbs[0].action = Some(Action::Search);
    let _ = render(
        &line,
        Rect::new(0, 0, 200, 1),
        &mut buf,
        &mut hits,
        &theme(),
    );
    let anchor = hits
        .notes_for(CONTEXT_NOTE)
        .find(|(s, _)| *s == CRUMB_SLOT)
        .map(|(_, n)| n);
    let Some(LayoutNote::Area(r)) = anchor else {
        panic!("no crumb anchor");
    };
    assert_eq!(
        buf[(r.x, 0)].symbol(),
        "1",
        "the anchor starts at the crumb"
    );
    assert_eq!(buf[(r.x - 2, 0)].symbol(), "·");
    assert_eq!(hits.hit(r.x - 2, 0), None, "the separator is inert");
    assert!(hits.hit(r.x, 0).is_some());
    // The second crumb has its own anchor.
    assert!(hits
        .notes_for(CONTEXT_NOTE)
        .any(|(s, _)| s == CRUMB_SLOT + 1));
}

#[test]
fn drop_order_keeps_sticky_chips_last() {
    let mut chips: Vec<QuickChip> = ["a", "b", "c"]
        .iter()
        .map(|l| QuickChip::filter(*l, false, Action::Search))
        .collect();
    chips.insert(1, QuickChip::command("clear", Action::Search));
    assert_eq!(chip_drop_order(&chips), vec![3, 2, 0, 1]);
}

/// L7: an active filter text is state. It truncates with `…` but its
/// *text* keeps 10 cells (the `/ ` key is extra, QA-1625), it outlasts the
/// crumbs, the badges and the switcher, and drops only when nothing but
/// the chip and the count is left.
#[test]
fn an_active_filter_truncates_to_ten_text_cells_and_outlasts_the_switcher() {
    let mut line = traffic();
    line.chips.clear();
    line.badges.push(Badge {
        text: "3 new ↓".into(),
        kind: BadgeKind::Accent,
        action: None,
    });
    let text = "host:shop.test method:POST status:500";
    line.filter = Some(FilterSlot::Active {
        key: "/".into(),
        text: text.into(),
    });
    let wide = at(&line, 120);
    assert!(wide.contains("status:500"), "{wide}");
    let mut saw_cut = false;
    let mut dropped_at = None;
    for w in (16..=120u16).rev() {
        let s = at(&line, w);
        assert!(s.contains("20"), "{w}: {s}");
        match s.find("/ host") {
            Some(i) => {
                // The text after `/ `, up to the gap before the count or
                // a badge.
                let rest = &s[i + 2..];
                let shown = rest.split("  ").next().unwrap_or_default();
                if shown.ends_with('…') {
                    saw_cut = true;
                    assert!(
                        crate::ui::width(shown) >= MIN_FILTER,
                        "{w}: text cut to {shown:?}: {s}"
                    );
                }
            }
            None => {
                dropped_at.get_or_insert(w);
                // Only the chip and the count are left (its ` flows`
                // takes leftover room back).
                let left = words(&s);
                assert!(
                    left == ["Traffic", "▾", "20"] || left == ["Traffic", "▾", "20", "flows"],
                    "{w}: {s}"
                );
            }
        }
        // At 60 columns the filter is there and the switcher shows the
        // active view only.
        if w == 60 {
            assert!(s.contains("/ host"), "{s}");
            assert!(s.contains("proxy") && !s.contains("sockets"), "{s}");
        }
    }
    assert!(saw_cut, "the filter text was never cut with …");
    assert!(
        dropped_at.is_some_and(|w| w < 40),
        "the filter dropped at {dropped_at:?}"
    );
}

/// Right after the chip (Held: no switcher), the first element sits two
/// blank cells away, like a view item after the chip.
#[test]
fn a_crumb_right_after_the_chip_keeps_a_two_cell_gap() {
    let mut line = ContextLine::lens(Lens::Held, None);
    line.crumbs = vec![Crumb {
        text: "proxy 127.0.0.1:8080".into(),
        action: None,
    }];
    line.count = Some(Count::of(0, "pending"));
    assert!(
        at(&line, 80).starts_with(" Held ▾ proxy 127.0.0.1:8080"),
        "{}",
        at(&line, 80)
    );
    // A switcher still keeps its own gap.
    assert!(at(&traffic(), 120).starts_with(" Traffic ▾ all  proxy"));
}

/// QA-1624: the `from` label before the source chips is muted, inert and
/// goes with the last chip it labels.
#[test]
fn the_chip_label_is_muted_inert_and_drops_with_its_chips() {
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::All));
    // Not `proxy`: that is also a view on this line.
    line.chips = ["ritual", "ffuf", "2xx", "3xx"]
        .iter()
        .map(|l| QuickChip::filter(*l, false, Action::Search))
        .collect();
    line.chip_label = Some(ChipLabel {
        text: "from",
        chips: 2,
    });
    line.count = Some(Count::of(20, "flows"));
    let th = theme();
    let wide = at(&line, 120);
    assert!(wide.contains("from ritual ffuf 2xx 3xx"), "{wide}");
    let mut buf = Buffer::empty(Rect::new(0, 0, 120, 1));
    let mut hits = HitMap::new();
    let _ = render(&line, Rect::new(0, 0, 120, 1), &mut buf, &mut hits, &th);
    // A cell column, not a byte offset (the chip's `▾` is three bytes).
    let x = wide
        .find("from")
        .map_or(0, |i| crate::ui::width(&wide[..i]));
    assert_eq!(buf[(x, 0)].fg, th.text_disabled);
    for dx in 0..4 {
        assert!(hits.hit(x + dx, 0).is_none(), "`from` is a target");
    }
    // Narrowing: `from` stays while a source chip does, then goes with it.
    for w in (20..120u16).rev() {
        let ws = words(&at(&line, w));
        let label = ws.iter().any(|x| x == "from");
        let source = ws.iter().any(|x| x == "ritual" || x == "ffuf");
        assert_eq!(label, source, "{w}: {ws:?}");
        if label {
            let i = ws.iter().position(|x| x == "from").unwrap_or(0);
            assert!(ws.get(i + 1).is_some_and(|x| x == "ritual"), "{ws:?}");
        }
    }
}

#[test]
fn an_open_field_grows_and_reports_its_caret() {
    let mut line = traffic();
    line.chips.clear();
    line.filter = Some(FilterSlot::Editing {
        prefix: "/ ".into(),
        input: Field::Text {
            text: "login",
            caret: 5,
        },
        placeholder: "url",
        focused: true,
    });
    let mut buf = Buffer::empty(Rect::new(0, 0, 80, 1));
    let mut hits = HitMap::new();
    let caret = render(&line, Rect::new(0, 0, 80, 1), &mut buf, &mut hits, &theme());
    let row: String = (0..80).map(|x| buf[(x, 0)].symbol().to_owned()).collect();
    let at = row.find("/ login").unwrap_or(0);
    let col = row[..at].chars().count() + "/ login".len();
    assert_eq!(
        caret,
        Some(Position::new(u16::try_from(col).unwrap_or(0), 0)),
        "{row}"
    );
    // The field is one search target across its room.
    let search: u16 = hits
        .regions()
        .iter()
        .filter(|(_, t)| *t == HitTarget::Button(Box::new(Action::Search)))
        .map(|(r, _)| r.width)
        .sum();
    // Grown past its natural 8 cells into the room the rest leaves.
    assert!(search > 8, "{search}");
}

fn recast(tabs: usize) -> ContextLine<'static> {
    let mut line = ContextLine::chip("Recast");
    line.switcher = Some(Switcher {
        items: (0..tabs)
            .map(|i| {
                Item::view(
                    format!("{} POST /api/v1/cart", i + 1),
                    i + 1 == tabs,
                    Action::RecastSelectTab(i),
                )
                .tab(Action::RecastRenameTab, Action::RecastCloseTabAt(i))
            })
            .collect(),
        tabs: Some(TabNav {
            prev: Action::RecastTabPrev,
            next: Action::RecastTabNext,
        }),
        plus: Some(Action::RecastNewTab),
        late: false,
    });
    line.target = Some(TargetSlot {
        scheme: "https://".into(),
        authority: "shop.example.test:8443".into(),
        path: "/api/v1/cart/items".into(),
        unset: None,
        editing: None,
        focused: false,
        action: Action::RecastEditTarget,
    });
    line.trail = Some(Trail {
        text: "3/3".into(),
        action: None,
    });
    line
}

#[test]
fn recasts_target_never_drops_and_gives_way_in_order() {
    let line = recast(3);
    let wide = at(&line, 160);
    assert!(
        // F2: the target stands without a `to`.
        wide.contains("  https://shop.example.test:8443/api/v1/cart/items")
            && wide.ends_with("3/3"),
        "{wide}"
    );
    let mut window = None;
    let mut collapsed = None;
    let mut no_trail = None;
    let mut no_scheme = None;
    let mut cut = None;
    for w in (40..160u16).rev() {
        let s = at(&line, w);
        assert!(
            s.contains("shop.example.test:8443"),
            "{w}: host:port is whole: {s}"
        );
        assert!(s.contains("Recast"), "{w}: {s}");
        if window.is_none() && (s.contains('›') || s.contains('‹')) {
            window = Some(w);
        }
        if collapsed.is_none() && !s.contains("1 POST") && !s.contains("2 POST") {
            collapsed = Some(w);
        }
        if no_trail.is_none() && !s.contains("3/3") {
            no_trail = Some(w);
        }
        if no_scheme.is_none() && !s.contains("https://") {
            no_scheme = Some(w);
        }
        if cut.is_none() && !s.contains("/api/v1/cart/items") {
            cut = Some(w);
        }
    }
    let (c, t, sc, p) = (
        collapsed.unwrap_or(0),
        no_trail.unwrap_or(0),
        no_scheme.unwrap_or(0),
        cut.unwrap_or(0),
    );
    assert!(
        c > t && t > sc && sc > p,
        "collapse {c} > trail {t} > scheme {sc} > path {p}"
    );
    assert!(window.is_some_and(|w| w >= c), "{window:?} {c}");
    // The `+` stays with the tabs.
    assert!(at(&line, 60).contains('+'), "{}", at(&line, 60));
}

#[test]
fn no_tabs_shows_new_tab() {
    let mut line = recast(0);
    line.target = None;
    line.trail = None;
    let s = at(&line, 80);
    assert!(s.contains("+ New tab"), "{s}");
}

#[test]
fn tiny_widths_never_panic() {
    let th = theme();
    for line in [traffic(), recast(5), ContextLine::chip("Extensions")] {
        for w in 0..30u16 {
            let mut buf = Buffer::empty(Rect::new(0, 0, w.max(1), 1));
            let mut hits = HitMap::new();
            let _ = render(&line, Rect::new(0, 0, w, 1), &mut buf, &mut hits, &th);
            let _ = fit(&line, w, &th);
        }
    }
}

#[test]
fn hits_cover_every_element() {
    let mut line = traffic();
    line.badges.push(Badge {
        text: "3 new ↓".into(),
        kind: BadgeKind::Accent,
        action: Some(Action::Intercept(InterceptCmd::ShowHistory)),
    });
    let mut buf = Buffer::empty(Rect::new(0, 0, 160, 1));
    let mut hits = HitMap::new();
    let _ = render(
        &line,
        Rect::new(0, 0, 160, 1),
        &mut buf,
        &mut hits,
        &theme(),
    );
    let actions: Vec<Action> = hits
        .regions()
        .iter()
        .filter_map(|(_, t)| match t {
            HitTarget::Button(a) => Some((**a).clone()),
            _ => None,
        })
        .collect();
    for want in [
        Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu),
        Action::SelectTab(crate::tools::ToolId::Logger.tab()),
        Action::Intercept(InterceptCmd::ShowHistory),
        Action::Intercept(InterceptCmd::ShowWebSockets),
        Action::Search,
    ] {
        assert!(
            actions.contains(&want),
            "{want:?} not a target: {actions:?}"
        );
    }
}

#[test]
fn one_counts_in_the_singular() {
    let n = |shown, total, noun| Count { shown, total, noun }.noun_text();
    assert_eq!(n(1, None, "flows"), "flow");
    assert_eq!(n(1, None, "canaries"), "canary");
    assert_eq!(n(2, None, "flows"), "flows");
    assert_eq!(n(1, Some(20), "flows"), "flows", "1 of 20 flows");
    assert_eq!(n(1, None, "pending"), "pending");
}

/// The caret of `line` at `w` cells and the row drawn.
fn caret_at(line: &ContextLine, w: u16) -> (Option<Position>, String) {
    let mut buf = Buffer::empty(Rect::new(0, 0, w, 1));
    let mut hits = HitMap::new();
    let caret = render(line, Rect::new(0, 0, w, 1), &mut buf, &mut hits, &theme());
    let row = (0..w).map(|x| buf[(x, 0)].symbol().to_owned()).collect();
    (caret, row)
}

/// QA (U2 review): a filter of wide characters keeps its caret on screen
/// and inside the field at every width.
#[test]
fn a_wide_char_field_keeps_its_caret() {
    let text = "界".repeat(60);
    for w in 40..=120u16 {
        let mut line = traffic();
        line.filter = Some(FilterSlot::Editing {
            prefix: "/ ".into(),
            input: Field::Text {
                text: &text,
                caret: 60,
            },
            placeholder: "url",
            focused: true,
        });
        let (caret, row) = caret_at(&line, w);
        assert!(caret.is_some(), "{w}: no caret: {row}");
        let x = usize::from(caret.map_or(0, |c| c.x));
        // The caret sits on the cell after the last drawn 界 (a wide
        // glyph's second cell is blank in the buffer).
        let cells: Vec<char> = row.chars().collect();
        let last = cells.iter().rposition(|c| *c == '界');
        assert_eq!(last.map(|l| l + 2), Some(x), "{w}: caret at {x}: {row}");
    }
}

/// QA (U2 review): editing a target longer than the line keeps the caret
/// on screen (the field scrolls to it), at every width.
#[test]
fn a_long_target_field_keeps_its_caret() {
    let input = LineInput::new(
        "https://a-very-long-subdomain.of-an-even-longer-host-name.example.test:8443",
    );
    for w in 40..=120u16 {
        let mut line = recast(3);
        if let Some(t) = &mut line.target {
            t.editing = Some(Field::Line(&input));
            t.focused = true;
        }
        let (caret, row) = caret_at(&line, w);
        assert!(
            caret.is_some_and(|c| c.x < w),
            "{w}: caret {caret:?}: {row}"
        );
        assert!(row.contains("8443"), "{w}: the caret end is shown: {row}");
    }
}

/// UX-02-04 (ux-loop iter 2): the Traffic line of the example project at
/// the list column's widths (100–149 columns give it 56–72 cells) keeps the
/// status chips: the folded crumb and the idle prompt give way first; an
/// active chip is named by a glyph and `clear` stays.
#[test]
fn the_status_chips_outlast_crumbs_and_the_idle_prompt() {
    let chips = |on: Option<usize>| -> Vec<QuickChip> {
        let mut v: Vec<QuickChip> = ["2xx", "3xx", "4xx", "5xx", "static", "scope"]
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let c = QuickChip::filter(*l, on == Some(i), Action::Search);
                match i {
                    4 => c.grouped().lasting(),
                    5 => c.lasting(),
                    _ => c,
                }
            })
            .collect();
        if on.is_some() {
            v.push(QuickChip::command("clear", Action::Search));
        }
        v
    };
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::Proxy));
    line.crumbs = vec![Crumb {
        text: "127.0.0.1:9002".into(),
        action: None,
    }];
    line.filter = Some(FilterSlot::Idle { key: "/".into() });
    line.chips = chips(None);
    line.count = Some(Count::of(20, "flows"));
    for w in [56u16, 62, 72] {
        let s = at(&line, w);
        for c in ["2xx", "3xx", "4xx", "5xx"] {
            assert!(words(&s).iter().any(|x| x == c), "{w}: {c} missing: {s}");
        }
        assert!(s.contains("20"), "{w}: {s}");
    }
    line.chips = chips(Some(2));
    line.count = Some(Count {
        shown: 4,
        total: Some(20),
        noun: "flows",
    });
    for w in [48u16, 56, 62, 72] {
        let s = at(&line, w);
        assert!(s.contains("● 4xx"), "{w}: {s}");
        assert!(s.contains("clear"), "{w}: {s}");
    }
}

/// P-DE-16: switching a filter on moves none of the chips: each is as wide
/// off as on, `clear` comes before them, and the count has room to grow.
#[test]
fn a_chip_keeps_its_place_when_it_is_switched_on() {
    let line = |on: Option<usize>| {
        let mut line = traffic();
        line.steady = true;
        line.crumbs.clear();
        line.chips = ["2xx", "3xx", "4xx", "5xx"]
            .iter()
            .enumerate()
            .map(|(i, l)| QuickChip::filter(*l, on == Some(i), Action::Search))
            .collect();
        if on.is_some() {
            line.chips
                .push(QuickChip::command("clear", Action::Search).passing());
            line.count = Some(Count {
                shown: 4,
                total: Some(20),
                noun: "flows",
            });
        }
        line
    };
    let places = |on| {
        let s = at(&line(on), 160);
        ["2xx", "3xx", "4xx", "5xx"].map(|l| s.find(l).map(|b| s[..b].chars().count()))
    };
    let off = places(None);
    assert!(off.iter().all(Option::is_some), "{off:?}");
    for i in 0..4 {
        assert_eq!(places(Some(i)), off, "chip {i}");
    }
    let s = at(&line(Some(0)), 160);
    assert!(s.find("clear") < s.find("● 2xx"), "{s}");
}

/// TRAFFICVIEW-2: a held crumb (`2 hosts ▾`) outlasts the chips' counts,
/// every idle chip and the tail of an active filter text; the other crumbs
/// go first, as before.
#[test]
fn a_held_crumb_outlasts_the_idle_chips() {
    let mut line = traffic();
    line.crumbs[0].text = "2 hosts ▾".into();
    line.crumbs_held = 1;
    line.steady = true;
    for c in &mut line.chips {
        c.count = Some("1234".into());
    }
    line.count = Some(Count::of(2468, "flows"));
    let s = at(&line, 80);
    assert!(s.contains("2 hosts ▾"), "{s}");
    assert!(s.contains("4xx") && !s.contains("GET"), "{s}");
    line.filter = Some(FilterSlot::Active {
        key: "/".into(),
        text: "host:a-rather-long-name.shop.test".into(),
    });
    line.chips
        .push(QuickChip::command("clear", Action::Search).passing());
    line.count = Some(Count {
        shown: 1234,
        total: Some(2468),
        noun: "flows",
    });
    let s = at(&line, 80);
    assert!(s.contains("2 hosts ▾"), "{s}");
    assert!(s.contains("clear") && s.contains("host:"), "{s}");
    // Not held: the crumb goes before the chips.
    line.crumbs_held = 0;
    assert!(!at(&line, 80).contains("hosts ▾"), "{}", at(&line, 80));
}

/// The room for the mark is Traffic's alone: elsewhere an idle chip is as
/// wide as its label.
#[test]
fn a_line_that_is_not_steady_keeps_its_chips_tight() {
    let s = at(&traffic(), 160);
    assert!(s.contains("2xx 3xx 4xx 5xx"), "{s}");
}
