//! Help content and Action-level tests.

use super::*;
use crate::action::MouseAt;
use crate::config::KeyLabels;
use crate::keymap::{Keymap, KeymapFile};

fn defaults() -> Keymap {
    match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    }
}

fn src<'a>(km: &'a Keymap, chain: &[Context], enhanced: bool) -> Source<'a> {
    Source {
        plugin: None,
        commands: None,
        quick_drawn: None,
        nodes: Vec::new(),
        labels: Labeler::new(km, enhanced, KeyLabels::Physical),
        chain: chain.to_vec(),
        env: Env::default(),
        project: None,
        terminal: TerminalNote::default(),
        // Lens: every bound action is listed (classic leaves out U4's peek and
        // view switches, which do nothing there).
    }
}

fn group<'g>(groups: &'g [Group], title: &str) -> &'g Group {
    match groups.iter().find(|g| g.title == title) {
        Some(g) => g,
        None => panic!(
            "no group {title:?} in {:?}",
            groups.iter().map(|g| &g.title).collect::<Vec<_>>()
        ),
    }
}

fn row<'g>(g: &'g Group, title: &str) -> &'g Row {
    match g.rows.iter().find(|r| r.title == title) {
        Some(r) => r,
        None => panic!("no row {title:?} in {}", g.title),
    }
}

fn labels(r: &Row) -> Vec<String> {
    r.keys
        .iter()
        .map(|k| {
            if k.deliverable {
                k.label.clone()
            } else {
                format!("{} (kitty)", k.label)
            }
        })
        .collect()
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

fn at(target: HitTarget) -> MouseAt {
    MouseAt {
        column: 0,
        row: 0,
        target: Some(target),
        mods: Mods::NONE,
    }
}

const RECAST_EDITOR: [Context; 2] = [Context::Editor, Context::Recast];

/// J1 UX review (shell spec §7.2): Here lists the tool's own contexts
/// first, then their built-ins, then the generic widget contexts, with
/// `Editor (built-in)` last; then Global, the notes and the rest.
#[test]
fn groups_put_the_tools_own_contexts_first_then_generic_then_global() {
    let km = defaults();
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let titles: Vec<&str> = gs.iter().map(|g| g.title.as_str()).collect();
    let pos = |t: &str| titles.iter().position(|x| *x == t);
    assert_eq!(titles.first(), Some(&"Recast"));
    assert!(pos("Recast") < pos("Editor"));
    assert!(pos("Editor") < pos("Editor (built-in)"));
    assert!(pos("Editor (built-in)") < pos("Global · Application"));
    let here: Vec<&str> = gs
        .iter()
        .filter(|g| g.section == Section::Here)
        .map(|g| g.title.as_str())
        .collect();
    assert_eq!(here.last(), Some(&"Editor (built-in)"));
    // Proxy history: own contexts, their built-in, then List.
    let chain = [Context::List, Context::History, Context::Proxy];
    let gs = groups(&src(&km, &chain, false));
    let here: Vec<&str> = gs
        .iter()
        .filter(|g| g.section == Section::Here)
        .map(|g| g.title.as_str())
        .collect();
    let at = |t: &str| here.iter().position(|x| *x == t);
    assert_eq!(here.first(), Some(&"History table"));
    assert!(at("History table") < at("History table (mouse)"));
    assert!(at("History table (mouse)") < at("List"));
    // Site map: the legend before List.
    let chain = [Context::List, Context::Sitemap, Context::Target];
    let gs = groups(&src(&km, &chain, false));
    let here: Vec<&str> = gs
        .iter()
        .filter(|g| g.section == Section::Here)
        .map(|g| g.title.as_str())
        .collect();
    let at = |t: &str| here.iter().position(|x| *x == t);
    assert!(at("Site map legend") < at("List"), "{here:?}");
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let titles: Vec<&str> = gs.iter().map(|g| g.title.as_str()).collect();
    let pos = |t: &str| titles.iter().position(|x| *x == t);
    assert!(pos("Recast") < pos("Global · Application"));
    assert!(pos("Global · Application") < pos("Global · Navigation"));
    assert!(pos("Global · Navigation") < pos("Mouse"));
    assert!(pos("Terminal") < pos("Ritual"));
    assert!(gs
        .iter()
        .skip_while(|g| g.section != Section::Elsewhere)
        .all(|g| g.section == Section::Elsewhere));
    // The Proxy history and Target built-ins are elsewhere here.
    assert_eq!(
        group(&gs, "History table (mouse)").section,
        Section::Elsewhere
    );
}

#[test]
fn rows_show_live_keys_deliverable_first_and_mark_kitty() {
    let km = defaults();
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let rep = group(&gs, "Recast");
    assert_eq!(labels(row(rep, "Cast request")), ["Ctrl+Space", "F5"]);
    assert_eq!(
        labels(row(rep, "Next request in history")),
        ["Alt+Shift+.", "Alt+→", "Ctrl+Shift+. (kitty)"]
    );
    let nav = group(&gs, "Global · Navigation");
    assert_eq!(
        labels(row(nav, "Go to Recast")),
        ["Alt+Shift+R", "Ctrl+Shift+R (kitty)"]
    );
    // With kitty: declared order, nothing marked.
    let gs = groups(&src(&km, &RECAST_EDITOR, true));
    let rep = group(&gs, "Recast");
    assert_eq!(
        labels(row(rep, "Next request in history")),
        ["Ctrl+Shift+.", "Alt+Shift+.", "Alt+→"]
    );
}

#[test]
fn shadowed_global_keys_say_what_they_do_here() {
    let km = defaults();
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let nav = group(&gs, "Global · Navigation");
    let next = row(nav, "Next tool");
    // Only the unshadowed chord is live; the others are in the aside in
    // the spec's phrasing.
    assert_eq!(labels(next), ["Ctrl+PgDn"]);
    assert_eq!(
        next.aside.as_deref(),
        Some("Alt+. Ctrl+. (in Recast: Next Recast tab)")
    );
    // A typing key in the editor: `?` types, F1 still opens help.
    let app = group(&gs, "Global · Application");
    let help = row(app, "Show keyboard shortcuts");
    assert_eq!(labels(help), ["F1"]);
    assert_eq!(help.aside.as_deref(), Some("? (types text in Editor)"));
}

#[test]
fn a_chord_listed_at_an_inner_level_is_not_repeated_outside() {
    let km = defaults();
    let gs = groups(&src(&km, &[Context::Palette], false));
    let pal = group(&gs, "Command palette");
    assert_eq!(labels(row(pal, "Confirm")), ["Enter"]);
    let nav = group(&gs, "Global · Navigation");
    assert!(
        nav.rows.iter().all(|r| r.title != "Confirm"),
        "{:?}",
        nav.rows
    );
}

/// Integration guard (Q1, Q5, U4, AP6 merged): in every known chain no
/// group lists a row twice, and the actions those items added are listed
/// in exactly the groups where their keys are bound (once in each).
#[test]
fn merged_items_list_each_action_once_in_every_chain() {
    let km = defaults();
    for chain in crate::keymap::KNOWN_CHAINS {
        let gs = groups(&src(&km, chain, true));
        for g in &gs {
            let mut seen = std::collections::BTreeSet::new();
            for r in &g.rows {
                assert!(
                    seen.insert(r.title.as_str()),
                    "{chain:?}: {:?} lists {:?} twice",
                    g.title,
                    r.title
                );
            }
        }
    }
    let listed_in = |chain: &[Context], id: &str| -> Vec<String> {
        let Some(action) = Action::from_id(id) else {
            panic!("{id}: no such action");
        };
        groups(&src(&km, chain, true))
            .into_iter()
            .filter(|g| g.rows.iter().any(|r| r.title == action.title()))
            .map(|g| g.title)
            .collect()
    };
    let scanner = [Context::List, Context::Scanner];
    for id in [
        "scanner.rerun",
        "scanner.rerun_edit",
        "scanner.open_traffic",
    ] {
        assert_eq!(listed_in(&scanner, id).len(), 1, "{id}");
    }
    // The peek key is one key in Proxy's two traffic tables (keybindings
    // §3.9): one row in each, nowhere else.
    let history = [Context::List, Context::History, Context::Proxy];
    assert_eq!(
        listed_in(&history, "traffic.peek"),
        ["History table", "WebSockets history"]
    );
    for id in ["shell.go_menu", "shell.mode_menu"] {
        assert_eq!(listed_in(&history, id).len(), 1, "{id}");
    }
}

#[test]
fn user_overrides_show_up() {
    let mut km = defaults();
    let file = match KeymapFile::parse("[recast]\n\"recast.cast\" = \"f9\"\n") {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = km.merge(&file) {
        panic!("{e}");
    }
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    assert_eq!(labels(row(group(&gs, "Recast"), "Cast request")), ["F9"]);
}

/// EG5b review item 3: the tag and note actions are generated rows with
/// their live keys, in their own group beside the Site map legend (not in
/// it), naming the way to them while no key is bound; never a raw id.
#[test]
fn the_tag_and_note_rows_follow_the_live_keymap() {
    let chain = [Context::List, Context::Sitemap, Context::Target];
    let km = defaults();
    let gs = groups(&src(&km, &chain, false));
    assert!(group(&gs, "Site map legend")
        .rows
        .iter()
        .all(|r| !r.title.contains("tag")));
    let g = group(&gs, "Tags and notes");
    assert_eq!(g.section, Section::Here);
    let add = row(g, "Add a tag…");
    assert!(add.keys.is_empty());
    assert_eq!(add.aside.as_deref(), Some("no key · click Tags · palette"));
    assert_eq!(
        row(g, "Edit the note…").aside.as_deref(),
        Some("no key · click Note · palette")
    );
    assert!(g.rows.iter().all(|r| !r.title.contains("graph.")));
    // Bound by the user: the row shows the key, and no fallback.
    let mut km = defaults();
    let file = match KeymapFile::parse("[sitemap]\n\"graph.tag_add\" = \"f9\"\n") {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = km.merge(&file) {
        panic!("{e}");
    }
    let gs = groups(&src(&km, &chain, false));
    let add = row(group(&gs, "Tags and notes"), "Add a tag…");
    assert_eq!(labels(add), ["F9"]);
    assert_eq!(add.aside, None);
    // Elsewhere (Recast) the group still lists it, with where it is bound.
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let g = group(&gs, "Tags and notes");
    assert_eq!(g.section, Section::Elsewhere);
    assert_eq!(
        row(g, "Add a tag…").aside.as_deref(),
        Some("F9 (in Site map)")
    );
}

#[test]
fn context_specific_built_ins_join_the_here_section() {
    let km = defaults();
    let chain = [Context::List, Context::History, Context::Proxy];
    let gs = groups(&src(&km, &chain, false));
    assert_eq!(group(&gs, "History table (mouse)").section, Section::Here);
    assert_eq!(group(&gs, "History table").section, Section::Here);
    assert_eq!(group(&gs, "Editor (built-in)").section, Section::Elsewhere);
    let chain = [Context::List, Context::Sitemap, Context::Target];
    let gs = groups(&src(&km, &chain, false));
    assert_eq!(group(&gs, "Site map legend").section, Section::Here);
}

#[test]
fn notes_cover_kitty_shift_mouse_macos_and_no_color() {
    let km = defaults();
    let mut s = src(&km, &[], false);
    let text = |s: &Source| -> String {
        groups(s)
            .iter()
            .filter(|g| g.section == Section::Notes)
            .flat_map(|g| g.rows.iter().map(|r| r.title.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let t = text(&s);
    assert!(t.contains("Keys marked (kitty) need the kitty keyboard protocol"));
    assert!(t.contains("Hold Shift to use your terminal's own selection"));
    assert!(t.contains("command palette (Ctrl+P)"), "{t}");
    assert!(!t.contains("macOS"));
    assert!(!t.contains("Colours are off"));
    s.env = Env {
        macos: true,
        no_color: Some(NoColor::Env),
    };
    let t = text(&s);
    assert!(t.contains("Use Option as Meta key"));
    assert!(t.contains("NO_COLOR is set"));
    s.env.no_color = Some(NoColor::Setting);
    assert!(text(&s).contains("color = \"none\""));
    s.labels.enhanced = true;
    assert!(text(&s).contains("Kitty keyboard protocol on"));
}

#[test]
fn every_bound_action_is_documented_somewhere() {
    let km = defaults();
    let all: Vec<String> = groups(&src(&km, &[], false))
        .iter()
        .flat_map(|g| g.rows.iter().map(|r| r.title.clone()))
        .collect();
    for ctx in Context::ALL {
        // BX3: the remote contexts have their own section, in the popup's
        // words (`browser_section_lists_every_glass_key`).
        if ctx.is_remote() {
            continue;
        }
        for (a, _) in km.declared_in(ctx) {
            assert!(
                all.iter().any(|t| t == a.title()),
                "{} in [{}] is missing",
                a.id(),
                ctx.name()
            );
        }
    }
}

#[test]
fn filter_matches_every_word_in_titles_keys_and_headings() {
    let km = defaults();
    let s = src(&km, &RECAST_EDITOR, false);
    let gs = filter(groups(&s), "cast request f5");
    assert_eq!(gs.len(), 1, "{gs:#?}");
    assert_eq!(gs[0].rows.len(), 1);
    assert_eq!(gs[0].rows[0].title, "Cast request");
    // A heading match keeps the whole group.
    let gs = filter(groups(&s), "MOUSE");
    assert!(gs.iter().any(|g| g.title == "Mouse" && g.rows.len() > 3));
    // Keys are searchable by label.
    let gs = filter(groups(&s), "alt+shift+r");
    assert!(gs
        .iter()
        .flat_map(|g| &g.rows)
        .any(|r| r.title == "Go to Recast"));
    assert!(filter(groups(&s), "zzqx").is_empty());
    assert_eq!(filter(groups(&s), "  ").len(), groups(&s).len());
}

#[test]
fn lines_put_asides_under_rows_and_one_divider_before_elsewhere() {
    let km = defaults();
    let ls = content(&src(&km, &RECAST_EDITOR, false), "");
    let dividers = ls.iter().filter(|l| matches!(l, Line::Divider(_))).count();
    assert_eq!(dividers, 1);
    let i = ls
        .iter()
        .position(|l| matches!(l, Line::Row(r) if r.title == "Next tool"))
        .unwrap_or(0);
    assert!(matches!(ls.get(i + 1), Some(Line::Aside(_))));
    assert!(!matches!(ls.first(), Some(Line::Blank)));
    // No divider when only elsewhere groups are filtered away.
    let ls = content(&src(&km, &RECAST_EDITOR, false), "send request");
    assert!(!ls.iter().any(|l| matches!(l, Line::Divider(_))));
}

#[test]
fn typing_filters_and_resets_the_scroll() {
    let mut h = Help::new();
    h.laid_out(100, 10);
    h.handle(&Action::PageDown, 3);
    assert_eq!(h.scroll, 9);
    for c in "send".chars() {
        assert_eq!(h.handle(&key(c), 3), Outcome::Open);
    }
    assert_eq!(h.query, "send");
    assert_eq!(h.scroll, 0);
    h.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)), 3);
    assert_eq!(h.query, "sen");
    h.handle(
        &Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::Backspace,
        )),
        3,
    );
    assert_eq!(h.query, "");
    h.handle(&Action::Paste("a\nb\u{7}".into()), 3);
    assert_eq!(h.query, "ab");
    h.handle(&Action::Paste("x".repeat(10_000)), 3);
    assert_eq!(h.query.chars().count(), MAX_QUERY_CHARS);
}

#[test]
fn scrolling_is_clamped_to_the_last_frame() {
    let mut h = Help::new();
    h.laid_out(30, 10);
    assert_eq!(h.max_scroll, 20);
    h.handle(&Action::ScrollUp, 3);
    assert_eq!(h.scroll, 0);
    h.handle(&Action::ScrollDown, 3);
    h.handle(&Action::FocusNext, 3);
    assert_eq!(h.scroll, 2);
    h.handle(&Action::PageDown, 3);
    assert_eq!(h.scroll, 11);
    h.handle(&Action::PageDown, 3);
    h.handle(&Action::PageDown, 3);
    assert_eq!(h.scroll, 20);
    h.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Home)), 3);
    assert_eq!(h.scroll, 0);
    h.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::End)), 3);
    assert_eq!(h.scroll, 20);
    // A taller frame (or a filter) pulls the offset back in range.
    h.laid_out(15, 10);
    assert_eq!(h.scroll, 5);
    h.laid_out(5, 10);
    assert_eq!(h.scroll, 0);
}

#[test]
fn wheel_scrolls_the_overlay_only() {
    let mut h = Help::new();
    h.laid_out(100, 10);
    let wheel = |target, dir| Action::Scroll {
        at: at(target),
        dir,
    };
    h.handle(&wheel(HitTarget::Overlay, ScrollDir::Down), 3);
    assert_eq!(h.scroll, 3);
    h.handle(&wheel(HitTarget::Backdrop, ScrollDir::Down), 3);
    assert_eq!(h.scroll, 3, "the wheel outside does nothing");
    h.handle(&wheel(HitTarget::Overlay, ScrollDir::Up), 1);
    assert_eq!(h.scroll, 2);
}

#[test]
fn esc_question_mark_f1_and_a_click_outside_close() {
    let mut h = Help::new();
    assert_eq!(h.handle(&Action::Cancel, 3), Outcome::Close);
    assert_eq!(h.handle(&Action::Help, 3), Outcome::Close);
    assert_eq!(h.handle(&key('?'), 3), Outcome::Close);
    assert_eq!(
        h.handle(&Action::Click(at(HitTarget::Backdrop)), 3),
        Outcome::Close
    );
    assert_eq!(
        h.handle(&Action::Click(at(HitTarget::Overlay)), 3),
        Outcome::Open
    );
    assert_eq!(
        h.handle(&Action::CommandPalette, 3),
        Outcome::Run(Action::CommandPalette)
    );
    assert_eq!(h.handle(&Action::Quit, 3), Outcome::Run(Action::Quit));
    // Everything else is trapped.
    assert_eq!(h.handle(&Action::SendToRecast, 3), Outcome::Open);
    assert_eq!(h.handle(&Action::Confirm, 3), Outcome::Open);
}

// ---------------------------------------------------------------------------
// QA [J1]: what the help says a key does here must be what the dispatcher
// does. The oracle is the real input path: a crossterm key event through
// `input::translate` along the same chain.
// ---------------------------------------------------------------------------

mod dispatch_oracle {
    use super::*;
    use crate::hit::tests::FakeClock;
    use crate::hit::{ClickConfig, ClickTracker, HitMap};
    use crate::keymap::KNOWN_CHAINS;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// A key event a terminal would send for `chord`.
    fn event(chord: &KeyChord) -> KeyEvent {
        let m = chord.mods;
        let mut mods = KeyModifiers::NONE;
        mods.set(KeyModifiers::CONTROL, m.ctrl);
        mods.set(KeyModifiers::ALT, m.alt);
        mods.set(KeyModifiers::SHIFT, m.shift);
        mods.set(KeyModifiers::SUPER, m.super_);
        let code = match chord.key {
            Key::Char(c) if m.shift && c.is_alphabetic() => {
                KeyCode::Char(c.to_uppercase().next().unwrap_or(c))
            }
            Key::Char(c) => KeyCode::Char(c),
            Key::Enter => KeyCode::Enter,
            Key::Esc => KeyCode::Esc,
            Key::Tab => KeyCode::Tab,
            Key::BackTab => {
                mods.insert(KeyModifiers::SHIFT);
                KeyCode::BackTab
            }
            Key::Backspace => KeyCode::Backspace,
            Key::Delete => KeyCode::Delete,
            Key::Insert => KeyCode::Insert,
            Key::Up => KeyCode::Up,
            Key::Down => KeyCode::Down,
            Key::Left => KeyCode::Left,
            Key::Right => KeyCode::Right,
            Key::Home => KeyCode::Home,
            Key::End => KeyCode::End,
            Key::PageUp => KeyCode::PageUp,
            Key::PageDown => KeyCode::PageDown,
            Key::Menu => KeyCode::Menu,
            Key::F(n) => KeyCode::F(n),
        };
        KeyEvent::new(code, mods)
    }

    /// What the app does with `chord` under `chain`: the bound action, or
    /// `None` when it reaches the focused widget as a plain key.
    fn dispatch(km: &Keymap, chain: &[Context], chord: &KeyChord) -> Option<Action> {
        let ev = event(chord);
        assert_eq!(KeyChord::from_key_event(&ev).as_ref(), Some(chord));
        let mut clicks = ClickTracker::new(FakeClock::new(), ClickConfig::default());
        match crate::input::translate(
            Event::Key(ev),
            km,
            chain,
            &HitMap::new(),
            &mut clicks,
            false,
        ) {
            Some(Action::Key(_)) | None => None,
            other => other,
        }
    }

    /// Every chord declared anywhere, by its full label. Two chords with
    /// one label would make the help ambiguous, so that fails too.
    fn by_label(km: &Keymap, labels: &Labeler) -> BTreeMap<String, KeyChord> {
        let mut out = BTreeMap::new();
        for ctx in Context::ALL {
            for (_, chords) in km.declared_in(ctx) {
                for c in chords {
                    let l = labels.full(c);
                    if let Some(prev) = out.insert(l.clone(), *c) {
                        assert_eq!(prev, *c, "two chords labelled {l:?}");
                    }
                }
            }
        }
        out
    }

    /// Groups that describe keymap levels of the chain (not built-ins).
    fn keymap_group(g: &Group, chain: &[Context]) -> bool {
        match g.section {
            Section::Here => levels(chain).any(|c| c.title() == g.title),
            Section::Global => g.title.starts_with("Global · "),
            Section::Notes | Section::Elsewhere => false,
        }
    }

    /// Checks one chain: every live key does what its row says, every
    /// aside says what the key does instead, and every chord the chain
    /// binds to a listed action shows up live exactly once.
    pub(super) fn check(km: &Keymap, chain: &[Context], enhanced: bool) {
        let s = src(km, chain, enhanced);
        let map = by_label(km, &s.labels);
        let chord = |label: &str| match map.get(label) {
            Some(c) => *c,
            None => panic!("{chain:?}: label {label:?} is no declared chord"),
        };
        let gs = groups(&s);
        let mut live: BTreeMap<KeyChord, String> = BTreeMap::new();
        for g in gs.iter().filter(|g| keymap_group(g, chain)) {
            for r in &g.rows {
                for k in &r.keys {
                    let c = chord(&k.label);
                    assert_eq!(k.deliverable, s.labels.deliverable(&c));
                    let did = dispatch(km, chain, &c);
                    // A row may narrow the title to where it acts
                    // (`row_title`, e.g. `(intercept)` in `[proxy]`).
                    let shown = did.as_ref().map(|a| {
                        if crate::help::row_title(Context::Proxy, a) == r.title {
                            r.title.clone()
                        } else {
                            a.title().to_owned()
                        }
                    });
                    assert_eq!(
                        shown.as_deref(),
                        Some(r.title.as_str()),
                        "{chain:?}: help lists {} for {:?} in {}",
                        k.label,
                        r.title,
                        g.title
                    );
                    // Keyed by what the chord runs (the row may narrow it).
                    let ran = did
                        .as_ref()
                        .map_or_else(String::new, |a| a.title().to_owned());
                    if let Some(prev) = live.insert(c, ran) {
                        panic!("{chain:?}: {} listed live twice ({prev:?})", k.label);
                    }
                }
                let Some(aside) = &r.aside else { continue };
                for part in aside.split("; ") {
                    let (keys, why) = match part.split_once(" (") {
                        Some((k, w)) => (k, w.strip_suffix(')').unwrap_or(w)),
                        None => panic!("{chain:?}: odd aside {part:?}"),
                    };
                    for label in keys.split_whitespace() {
                        let c = chord(label);
                        let did = dispatch(km, chain, &c);
                        if let Some(rest) = why.strip_prefix("types text in ") {
                            assert_eq!(did, None, "{chain:?}: {label} said to type");
                            let first = levels(chain).find(|l| l.is_text_entry());
                            assert_eq!(first.map(Context::title), Some(rest));
                            continue;
                        }
                        let (at, title) =
                            match why.strip_prefix("in ").and_then(|w| w.split_once(": ")) {
                                Some(p) => p,
                                None => panic!("{chain:?}: odd aside {part:?}"),
                            };
                        let Some(did) = did else {
                            panic!("{chain:?}: {label} said to run {title} but types")
                        };
                        assert_eq!(did.title(), title, "{chain:?}: aside {part:?}");
                        assert_ne!(did.title(), r.title, "{chain:?}: aside of itself");
                        let winner = levels(chain).find(|l| km.bound(*l, &c).is_some());
                        assert_eq!(winner.map(Context::title), Some(at), "{part:?}");
                    }
                }
            }
        }
        // Completeness: every chord the chain declares that dispatches to
        // a listed action is live under that action.
        for level in levels(chain) {
            for (_, chords) in km.declared_in(level) {
                for c in chords {
                    let Some(did) = dispatch(km, chain, c) else {
                        continue;
                    };
                    if hidden(&did) {
                        continue;
                    }
                    assert_eq!(
                        live.get(c).map(String::as_str),
                        Some(did.title()),
                        "{chain:?}: {} runs {:?} but the help does not say so",
                        s.labels.full(c),
                        did.title()
                    );
                }
            }
        }
        // Elsewhere only lists contexts the chain does not reach.
        let here: BTreeSet<&str> = levels(chain).map(Context::title).collect();
        for g in gs.iter().filter(|g| g.section == Section::Elsewhere) {
            assert!(!here.contains(g.title.as_str()), "{chain:?}: {}", g.title);
        }
    }

    #[test]
    fn help_titles_name_one_action_each() {
        // QA-2767: a tab switch and the action that goes to the same place
        // share their title (`Go to Recast`), as the palette's one merged
        // row does; no other two actions may.
        let twins = crate::palette::merged_pairs(&Action::all());
        assert!(!twins.is_empty());
        let mut seen = BTreeMap::new();
        for a in Action::all().iter().filter(|a| !hidden(a)) {
            if twins.iter().any(|(tab, _)| tab == a) {
                continue;
            }
            if let Some(prev) = seen.insert(a.title(), a.id()) {
                panic!("{prev} and {} are both {:?} in the help", a.id(), a.title());
            }
        }
    }

    #[test]
    fn help_matches_dispatch_for_every_known_chain() {
        let km = defaults();
        for chain in KNOWN_CHAINS {
            for enhanced in [false, true] {
                check(&km, chain, enhanced);
            }
        }
    }

    #[test]
    fn a_chord_moved_to_a_twin_is_no_aside_of_itself() {
        // QA-3006: `tab.select.3` and `recast.switch_to` are both `Go to
        // Recast`; giving the tab switch Recast's chord must not leave an
        // aside on the twin's row naming its own title.
        let mut km = defaults();
        let file = KeymapFile::parse("[global]\n\"tab.select.3\" = [\"ctrl+shift+r\"]\n");
        let file = file.unwrap_or_else(|e| panic!("{e}"));
        km.merge(&file).unwrap_or_else(|e| panic!("{e}"));
        for chain in KNOWN_CHAINS {
            for enhanced in [false, true] {
                check(&km, chain, enhanced);
            }
        }
    }

    /// Chords a user might write: typing keys, editing keys, chords the
    /// defaults already use, kitty-only ones.
    const CHORDS: &[&str] = &[
        "?",
        "j",
        "shift+j",
        "x",
        "enter",
        "esc",
        "tab",
        "backtab",
        "up",
        "down",
        "home",
        "pageup",
        "backspace",
        "space",
        "f1",
        "f5",
        "ctrl+space",
        "ctrl+p",
        "ctrl+r",
        "ctrl+shift+r",
        "alt+shift+r",
        "ctrl+.",
        "alt+.",
        "ctrl+>",
        "alt+right",
        "ctrl+t",
        "ctrl+q",
        "shift+f10",
        "menu",
        "alt+m",
        "ctrl+i",
        "super+k",
    ];

    fn ids() -> Vec<&'static str> {
        Action::all().iter().map(Action::id).collect()
    }

    fn overrides() -> impl Strategy<Value = String> {
        let ctx = 0..Context::ALL.len();
        let id = 0..ids().len();
        let chords = proptest::collection::vec(0..CHORDS.len(), 0..3);
        proptest::collection::vec((ctx, id, chords), 1..24).prop_map(|entries| {
            let mut by_ctx: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
            let ids = ids();
            for (c, i, cs) in entries {
                let ctx = Context::ALL.get(c).map_or("global", |c| c.name());
                let id = ids.get(i).copied().unwrap_or("app.quit");
                let chords = cs.iter().filter_map(|i| CHORDS.get(*i).copied()).collect();
                by_ctx.entry(ctx).or_default().insert(id, chords);
            }
            let mut toml = String::new();
            for (ctx, entries) in by_ctx {
                toml.push_str(&format!("[{ctx}]\n"));
                for (id, chords) in entries {
                    let list: Vec<String> = chords.iter().map(|c| format!("{c:?}")).collect();
                    toml.push_str(&format!("{id:?} = [{}]\n", list.join(", ")));
                }
            }
            toml
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

        /// User overrides (rebinds, unbinds, conflicts, shadowing) never
        /// make the help disagree with dispatch.
        #[test]
        fn help_matches_dispatch_with_user_overrides(toml in overrides()) {
            let mut km = defaults();
            let file = match KeymapFile::parse(&toml) {
                Ok(f) => f,
                Err(e) => panic!("{e}\n{toml}"),
            };
            if let Err(e) = km.merge(&file) {
                panic!("{e}\n{toml}");
            }
            for chain in KNOWN_CHAINS {
                check(&km, chain, false);
            }
        }
    }
}

/// QA-83: the Terminal note names the `↳` marker the overlay actually draws.
#[test]
fn the_terminal_note_names_the_aside_marker() {
    let km = defaults();
    let gs = groups(&src(&km, &RECAST_EDITOR, false));
    let terminal = gs
        .iter()
        .find(|g| g.title == "Terminal")
        .expect("a Terminal group");
    assert!(terminal
        .rows
        .iter()
        .any(|r| r.title.contains("↳") && r.title.contains("something else")));
    assert!(!terminal.rows.iter().any(|r| r.title.contains("brackets")));
}

/// G3 UX §10 #5, #6: over the Logger the help lists the filter terms and
/// the border buttons; elsewhere neither shows, and the history groups
/// are named after the `[history]` table.
#[test]
fn logger_help_has_its_filter_terms_and_border_buttons() {
    let km = defaults();
    let chain = [Context::List, Context::History, Context::Logger];
    let gs = groups(&src(&km, &chain, false));
    let terms = group(&gs, "Logger filter terms");
    assert_eq!(terms.section, Section::Here);
    for key in [
        "host:shop.test",
        "method:post",
        "status:4xx",
        "source:recast",
    ] {
        assert!(
            terms
                .rows
                .iter()
                .any(|r| r.keys.iter().any(|k| k.label == key)),
            "{key}: {terms:?}"
        );
    }
    let mouse = group(&gs, "History table (mouse)");
    assert!(mouse
        .rows
        .iter()
        .any(|r| r.title.contains("Pause or resume")));
    assert!(mouse.rows.iter().any(|r| r.title.contains("Clear the log")));

    let chain = [Context::List, Context::History, Context::Proxy];
    let gs = groups(&src(&km, &chain, false));
    assert!(!gs.iter().any(|g| g.title == "Logger filter terms"));
    let mouse = group(&gs, "History table (mouse)");
    assert!(!mouse.rows.iter().any(|r| r.title.contains("Pause")));
}

/// BX3 (`hexglass.md` §3.3): "HEXE's browser" lists the four Chrome
/// shortcuts with `(in HEXE's browser)` and every menu letter, from the live
/// keymap, under its note; the remote keys never show under "Elsewhere".
#[test]
fn browser_section_lists_every_glass_key() {
    let km = defaults();
    let gs = groups(&src(&km, &[], false));
    let section = gs
        .iter()
        .find(|g| g.title == "HEXE's browser")
        .unwrap_or_else(|| panic!("no HEXE's browser section"));
    let titles: Vec<&str> = section.rows.iter().map(|r| r.title.as_str()).collect();
    assert!(titles.contains(&crate::glass::HELP_NOTE), "{titles:?}");
    assert!(
        titles.contains(&"Open the HEXE menu (in HEXE's browser)"),
        "{titles:?}"
    );
    assert_eq!(titles.len(), 5, "the note and four shortcuts: {titles:?}");
    let letters = gs
        .iter()
        .find(|g| g.title == "HEXE's browser · menu letters")
        .unwrap_or_else(|| panic!("no letters block"));
    assert_eq!(letters.rows.len(), crate::glass::Row::ALL.len());
    for g in gs.iter().filter(|g| g.section == Section::Elsewhere) {
        assert!(!g.title.contains("HEXE's browser"), "{}", g.title);
    }
}
