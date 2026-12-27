//! "Your setup" state: defaults, the rows, Space, `Enter` and `Esc` at a
//! first start and on a reopen, the checks list and its filter, the line
//! that is always shown.

use super::*;
use crate::keymap::chord::KeyChord;
use hexe_core::findings::Severity;

fn entry(id: &str, name: &str, class: CheckClass, sev: Severity) -> CatalogEntry {
    CatalogEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        class,
        severity: Some(sev),
        max_requests: (class != CheckClass::Passive).then_some(6),
        builtin: true,
    }
}

fn facts() -> Facts {
    Facts {
        terminal: "kitty in tmux".to_owned(),
        colours: (
            "Match my terminal (dark)".to_owned(),
            "default accent".to_owned(),
        ),
        sources: [
            Source::Detected,
            Source::Detected,
            Source::Default,
            Source::Default,
            Source::Default,
            Source::Default,
        ],
        eye_held: None,
        eye_16: false,
        catalog: Some(vec![
            entry(
                "csp-missing",
                "CSP missing",
                CheckClass::Passive,
                Severity::Low,
            ),
            entry(
                "open-redirect",
                "Open redirect",
                CheckClass::Active,
                Severity::Medium,
            ),
            entry(
                "path-traversal",
                "Path traversal",
                CheckClass::Active,
                Severity::High,
            ),
            entry(
                "reflected",
                "Reflected input",
                CheckClass::Active,
                Severity::Info,
            ),
            entry(
                "limit-overrun",
                "Limit overrun",
                CheckClass::Intrusive,
                Severity::High,
            ),
        ]),
        can_save: true,
    }
}

/// The first start's proposal: eye candy and passive on, nothing that
/// sends.
fn defaults() -> Values {
    Values {
        eyecandy: true,
        passive: true,
        active: false,
        intrusive: false,
    }
}

fn first() -> SetupCard {
    SetupCard::new(defaults(), facts(), true)
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

const SPACE: Key = Key::Char(' ');

#[test]
fn enter_takes_the_card_as_shown_from_any_row() {
    let mut c = first();
    assert_eq!(
        c.handle(&Action::Confirm),
        Outcome::Close(Close::Use(defaults()))
    );
    let mut c = first();
    for _ in 0..4 {
        c.handle(&Action::ScrollDown);
    }
    assert_eq!(c.row, Row::Active);
    assert_eq!(
        c.handle(&Action::Confirm),
        Outcome::Close(Close::Use(defaults()))
    );
}

#[test]
fn esc_at_a_first_start_keeps_the_defaults_it_opened_with() {
    let mut c = first();
    c.handle(&Action::ScrollDown);
    c.handle(&Action::ScrollDown);
    assert_eq!(c.handle(&key(SPACE)), Outcome::Changed);
    assert!(!c.values.eyecandy);
    // What the user changed is dropped: the safe defaults apply.
    assert_eq!(
        c.handle(&Action::Cancel),
        Outcome::Close(Close::Defaults(defaults()))
    );
}

#[test]
fn esc_on_a_reopened_card_changes_nothing() {
    let mut c = SetupCard::new(defaults(), facts(), false);
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Passive)));
    assert_eq!(c.handle(&Action::Cancel), Outcome::Close(Close::Nothing));
    let mut c = SetupCard::new(defaults(), facts(), false);
    assert_eq!(
        c.handle(&Action::Setup(SetupCmd::Cancel)),
        Outcome::Close(Close::Nothing)
    );
    // Its Tab ring has the Cancel button; Enter there closes too.
    let mut c = SetupCard::new(defaults(), facts(), false);
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Use);
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Cancel);
    assert_eq!(c.handle(&Action::Confirm), Outcome::Close(Close::Nothing));
}

#[test]
fn space_changes_the_focused_row() {
    let mut c = first();
    assert_eq!(c.handle(&key(SPACE)), Outcome::Terminal);
    c.handle(&Action::ScrollDown);
    assert_eq!(c.handle(&key(SPACE)), Outcome::Colours);
    c.handle(&Action::ScrollDown);
    // Arriving on eye candy plays its preview.
    assert_eq!(c.row, Row::EyeCandy);
    assert_eq!(c.handle(&key(SPACE)), Outcome::Changed);
    assert!(!c.values.eyecandy);
    c.handle(&Action::ScrollDown);
    assert_eq!(c.handle(&key(SPACE)), Outcome::Changed);
    assert!(!c.values.passive);
    assert_eq!(c.handle(&Action::ScrollUp), Outcome::Preview);
}

#[test]
fn intrusive_needs_active_and_a_tick_is_never_hidden() {
    let mut c = first();
    assert!(c.row_disabled(Row::Intrusive));
    // Greyed: Space and a click change nothing.
    assert_eq!(
        c.handle(&Action::Setup(SetupCmd::Toggle(Row::Intrusive))),
        Outcome::Open
    );
    assert!(!c.values.intrusive);
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Active)));
    assert!(!c.row_disabled(Row::Intrusive));
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Intrusive)));
    assert_eq!(c.values.get(Row::Intrusive), Some(true));
    // Active off again: a tick made on this card goes with it, so nothing
    // comes on unseen with active checks later.
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Active)));
    assert_eq!(c.values.get(Row::Intrusive), Some(false));
    assert!(!c.values.intrusive && !c.intrusive_waits());
    match c.handle(&Action::Setup(SetupCmd::Use)) {
        Outcome::Close(Close::Use(v)) => assert!(!v.active && !v.intrusive),
        other => panic!("{other:?}"),
    }

    // Review 8: `intrusive_checks = true` that was in effect when the card
    // opened is shown (ticked, greyed, waiting) while active is off, in the
    // row, the tree and the summary, and stays as it was.
    let stored = Values {
        active: false,
        intrusive: true,
        ..defaults()
    };
    let mut c = SetupCard::new(stored, facts(), false);
    assert_eq!(c.values.get(Row::Intrusive), Some(true), "the tick shows");
    assert!(c.row_disabled(Row::Intrusive) && c.intrusive_waits());
    assert!(
        c.summary_forms()[0].contains("intrusive off"),
        "not in effect"
    );
    let text = crate::tree::snapshot::snapshot(&tree(&c));
    assert!(text.contains("waits for active checks"), "{text}");
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Active)));
    assert!(c.values.intrusive && !c.intrusive_waits(), "on with active");
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Active)));
    assert!(c.values.intrusive, "the file's value is not dropped");
    match c.handle(&Action::Setup(SetupCmd::Use)) {
        Outcome::Close(Close::Use(v)) => assert_eq!(v, stored),
        other => panic!("{other:?}"),
    }
}

/// Review 6: a held or typed-ahead `Enter` (the statement before the card
/// is acknowledged with the same key) does not answer the card; `Esc`
/// and everything else work at once.
#[test]
fn enter_does_not_count_right_after_the_card_opened() {
    let t0 = Instant::now();
    let mut c = first();
    c.armed_at = Some(t0 + ARM);
    for early in [t0, t0 + ARM / 2] {
        assert_eq!(c.handle_at(&Action::Confirm, early), Outcome::Open);
        assert_eq!(
            c.handle_at(&Action::Setup(SetupCmd::Use), early),
            Outcome::Open
        );
    }
    assert!(!c.armed(t0) && c.armed(t0 + ARM));
    // Moving and ticking are not held back.
    assert_eq!(
        c.handle_at(&Action::Setup(SetupCmd::Toggle(Row::Passive)), t0),
        Outcome::Changed
    );
    c.handle_at(&Action::Setup(SetupCmd::Toggle(Row::Passive)), t0);
    assert_eq!(
        c.handle_at(&Action::Confirm, t0 + ARM),
        Outcome::Close(Close::Use(defaults()))
    );
    let mut c = first();
    c.armed_at = Some(t0 + ARM);
    assert_eq!(
        c.handle_at(&Action::Cancel, t0),
        Outcome::Close(Close::Defaults(defaults()))
    );
}

/// Review 5: the passive checks are listed before the probe checks have
/// loaded; such a list is "loading", never "0 active · 0 intrusive".
#[test]
fn a_list_without_a_check_that_sends_is_not_whole_yet() {
    let passive = entry(
        "csp-missing",
        "CSP missing",
        CheckClass::Passive,
        Severity::Low,
    );
    assert_eq!(whole(Vec::new()), None);
    assert_eq!(whole(vec![passive.clone()]), None);
    let both = vec![
        passive,
        entry(
            "open-redirect",
            "Open redirect",
            CheckClass::Active,
            Severity::Medium,
        ),
    ];
    assert_eq!(whole(both.clone()), Some(both));
    let mut f = facts();
    f.catalog = None;
    let c = SetupCard::new(defaults(), f, true);
    assert_eq!(c.facts.count(CheckClass::Active), None);
    assert!(
        !c.summary_forms()[0].contains('0'),
        "{:?}",
        c.summary_forms()
    );
}

/// Review 9: every command of the card is an action on a node.
#[test]
fn preview_and_flip_are_on_nodes() {
    let mut c = first();
    let text = crate::tree::snapshot::snapshot(&tree(&c));
    assert!(text.contains("setup.flip"), "{text}");
    assert!(!text.contains("setup.preview"), "no preview on this row");
    c.handle(&Action::Setup(SetupCmd::Row(Row::EyeCandy)));
    let text = crate::tree::snapshot::snapshot(&tree(&c));
    assert!(text.contains("setup.preview"), "{text}");
    for cmd in ["setup.change", "setup.use", "setup.flip"] {
        assert!(text.contains(cmd), "{cmd}");
    }
}

#[test]
fn eye_candy_held_off_cannot_be_ticked() {
    let mut f = facts();
    f.eye_held = Some("reduced motion is set (NO_MOTION)".to_owned());
    let mut c = SetupCard::new(defaults(), f, true);
    assert!(c.row_disabled(Row::EyeCandy));
    assert!(!c.eye_shown());
    assert_eq!(
        c.handle(&Action::Setup(SetupCmd::Toggle(Row::EyeCandy))),
        Outcome::Open
    );
    assert!(c.values.eyecandy, "the stored value is not touched");
}

#[test]
fn the_checks_of_the_focused_class_worst_first_and_filtered() {
    let mut c = first();
    assert!(c.checks().is_empty(), "the terminal row lists none");
    c.handle(&Action::Setup(SetupCmd::Row(Row::Active)));
    let ids: Vec<&str> = c.checks().iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["path-traversal", "open-redirect", "reflected"]);
    // `/` types into the filter; name and id both match.
    c.handle(&Action::Search);
    assert_eq!(c.focus, Focus::Filter);
    for ch in "redir".chars() {
        c.handle(&key(Key::Char(ch)));
    }
    let ids: Vec<&str> = c.checks().iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["open-redirect"]);
    // Space is a character there, not a change.
    c.handle(&key(SPACE));
    assert!(!c.values.active);
    // Esc: the text first, then the field, then the pane, then the card.
    assert_eq!(c.handle(&Action::Cancel), Outcome::Open);
    assert_eq!(c.filter.text(), "");
    assert_eq!(c.handle(&Action::Cancel), Outcome::Open);
    assert_eq!(c.focus, Focus::Checks);
    assert_eq!(c.handle(&Action::Cancel), Outcome::Open);
    assert_eq!(c.focus, Focus::Rows);
    assert!(matches!(c.handle(&Action::Cancel), Outcome::Close(_)));
}

#[test]
fn tab_and_the_arrows_reach_the_checks() {
    let mut c = first();
    // No checks pane for a look row: Tab goes to the button.
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Use);
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Rows);
    c.handle(&Action::Setup(SetupCmd::Row(Row::Active)));
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Checks);
    c.handle(&Action::ScrollDown);
    c.handle(&Action::ScrollDown);
    c.handle(&Action::ScrollDown);
    assert_eq!(c.check, 2, "the list stops at its end");
    assert_eq!(c.row, Row::Active, "the rows do not move meanwhile");
    c.handle(&key(Key::Left));
    assert_eq!(c.focus, Focus::Rows);
    c.handle(&key(Key::Right));
    assert_eq!(c.focus, Focus::Checks);
    // Another row starts its list at the top, unfiltered.
    c.handle(&Action::Setup(SetupCmd::Row(Row::Passive)));
    assert_eq!((c.check, c.filter.text()), (0, ""));
    // Without the list loaded there is no pane to Tab into.
    let mut f = facts();
    f.catalog = None;
    let mut c = SetupCard::new(defaults(), f, true);
    c.handle(&Action::Setup(SetupCmd::Row(Row::Active)));
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Use);
}

#[test]
fn the_summary_names_what_is_on_with_live_counts() {
    let mut c = first();
    let forms = c.summary_forms();
    assert_eq!(
        forms[0],
        "1 passive checks on · 3 active off · 1 intrusive off. HEXE's scanner sends nothing."
    );
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Active)));
    assert!(
        c.summary_forms()[0].ends_with("Nothing is sent until you start a check."),
        "{:?}",
        c.summary_forms()
    );
    // Counts come from the list, never from text: none loaded, none said.
    let mut f = facts();
    f.catalog = None;
    let c = SetupCard::new(defaults(), f, true);
    assert_eq!(
        c.summary_forms()[0],
        "passive checks on · active off · intrusive off. HEXE's scanner sends nothing."
    );
}

#[test]
fn the_palette_and_quit_close_it() {
    let mut c = first();
    assert_eq!(
        c.handle(&Action::CommandPalette),
        Outcome::Run(Action::CommandPalette)
    );
    // A click outside does nothing.
    assert_eq!(c.handle(&Action::Redraw), Outcome::Open);
}

#[test]
fn only_open_is_bindable_and_every_command_has_an_id() {
    assert_eq!(SetupCmd::all(), vec![SetupCmd::Open]);
    assert_eq!(SetupCmd::Open.meta().0, "setup.open");
    for cmd in [
        SetupCmd::Row(Row::Active),
        SetupCmd::Toggle(Row::Active),
        SetupCmd::Change,
        SetupCmd::Use,
        SetupCmd::Cancel,
        SetupCmd::Filter,
        SetupCmd::Check(0),
        SetupCmd::Preview,
        SetupCmd::Flip,
    ] {
        let (id, title, cat) = cmd.meta();
        assert!(id.starts_with("setup.") && !title.is_empty());
        assert_eq!(cat, Category::Mouse);
    }
}

/// The tree gate: the card's nodes, their states and actions, as a
/// snapshot beside the cell snapshots (`docs/ux/first-run.md` "Tree
/// schema"). Nothing on it is offered to an agent.
#[test]
fn the_tree_names_every_row_its_state_and_action() {
    let mut c = first();
    insta::assert_snapshot!(
        "setup_tree_first_start",
        crate::tree::snapshot::snapshot(&tree(&c))
    );
    c.handle(&Action::Setup(SetupCmd::Row(Row::Active)));
    c.handle(&Action::FocusNext);
    c.handle(&Action::ScrollDown);
    let t = tree(&c);
    insta::assert_snapshot!(
        "setup_tree_active_checks",
        crate::tree::snapshot::snapshot(&t)
    );
    for node in t.nodes() {
        for a in &node.actions {
            assert_eq!(
                a.agent,
                hexe_core::tree::AgentExposure::Never,
                "{} offers {:?} to agents",
                node.label.text,
                a.name
            );
        }
    }
    // A check file's words are someone else's.
    let mut f = facts();
    if let Some(list) = f.catalog.as_mut() {
        list.push(CatalogEntry {
            id: "mine".to_owned(),
            name: "Pasted from a share string".to_owned(),
            class: CheckClass::Active,
            severity: None,
            max_requests: Some(3),
            builtin: false,
        });
    }
    let mut c = SetupCard::new(defaults(), f, false);
    c.handle(&Action::Setup(SetupCmd::Row(Row::Active)));
    let t = tree(&c);
    let mine = t
        .nodes()
        .iter()
        .find(|n| n.value.as_ref().is_some_and(|v| v.text == "mine"))
        .unwrap_or_else(|| panic!("no node for the user's check"));
    assert!(mine.label.is_untrusted());
    assert!(
        t.nodes().iter().any(|n| n.label.text == "Cancel"),
        "a reopen has Cancel"
    );
}

/// PROJECT-1: a config reload under the card moves the rows the user did not
/// change, keeps the ones they did, and moves what `Esc` goes back to.
#[test]
fn a_reload_moves_only_the_rows_the_user_did_not_change() {
    let on = Values {
        active: true,
        intrusive: true,
        ..defaults()
    };
    let mut c = SetupCard::new(on, facts(), true);
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::EyeCandy)));
    // Everything else moved in the file; eye candy too, to what it was not.
    let file = Values {
        eyecandy: true,
        passive: false,
        active: false,
        intrusive: true,
    };
    c.rebase(file);
    let want = Values {
        eyecandy: false,
        ..file
    };
    assert_eq!(c.values, want);
    // A later reload still knows which row is the user's.
    c.rebase(want);
    c.rebase(file);
    assert_eq!(c.values, want);
    assert_eq!(
        c.handle(&Action::Setup(SetupCmd::Use)),
        Outcome::Close(Close::Use(want))
    );
    assert_eq!(
        c.handle(&Action::Cancel),
        Outcome::Close(Close::Defaults(file))
    );

    // Changed and changed back is not changed.
    let mut c = SetupCard::new(on, facts(), false);
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Passive)));
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Passive)));
    c.rebase(file);
    assert_eq!(c.values, file);

    // An intrusive tick of this card does not wait unseen behind active
    // checks the file turned off.
    let active = Values {
        active: true,
        ..defaults()
    };
    let mut c = SetupCard::new(active, facts(), false);
    c.handle(&Action::Setup(SetupCmd::Toggle(Row::Intrusive)));
    c.rebase(defaults());
    assert_eq!(c.values, defaults());
}
