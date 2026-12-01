//! The "Your terminal" state machine: preselection, moves, boxes and what
//! each close writes (§6.3).

use super::*;
use crate::terminal::profile::Confidence;

fn kitty_in_tmux() -> Detection {
    Detection {
        terminal: TerminalId::Kitty,
        multiplexer: Some(Multiplexer::Tmux),
        confidence: Confidence::Medium,
        evidence: vec!["KITTY_WINDOW_ID".to_owned()],
    }
}

fn first() -> TerminalChoice {
    TerminalChoice::new(
        kitty_in_tmux(),
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
        true,
    )
}

#[test]
fn the_detected_row_and_box_are_preselected() {
    let t = first();
    assert_eq!(t.cursor, TerminalId::Kitty);
    assert_eq!(t.multiplexer, Some(Multiplexer::Tmux));
    assert!(!t.moved);
    assert_eq!(t.auto_label(), "[ Skip ]");
}

#[test]
fn accepting_the_detected_row_writes_only_seen() {
    let mut t = first();
    assert_eq!(t.handle(&Action::Confirm), Outcome::Close(Write::Seen));
    // Moving away and back is still the detected row.
    let mut t = first();
    t.handle(&Action::ScrollDown);
    t.handle(&Action::ScrollUp);
    assert_eq!(t.handle(&Action::Confirm), Outcome::Close(Write::Seen));
}

#[test]
fn a_changed_row_writes_terminal_and_multiplexer() {
    let mut t = first();
    t.handle(&Action::ScrollDown);
    assert_eq!(t.cursor, TerminalId::WezTerm);
    assert!(t.moved);
    assert_eq!(
        t.handle(&Action::Confirm),
        Outcome::Close(Write::Choice(
            TerminalSetting::Fixed(TerminalId::WezTerm),
            MultiplexerSetting::Fixed(Multiplexer::Tmux)
        ))
    );
    // Unticking the box alone is a change too.
    let mut t = first();
    t.handle(&Action::Terminal(TermCmd::Toggle(Multiplexer::Tmux)));
    assert_eq!(t.multiplexer, None);
    assert_eq!(
        t.handle(&Action::Terminal(TermCmd::Use)),
        Outcome::Close(Write::Choice(
            TerminalSetting::Fixed(TerminalId::Kitty),
            MultiplexerSetting::None
        ))
    );
}

#[test]
fn esc_and_keep_auto_keep_auto_and_mark_seen() {
    let mut t = first();
    t.handle(&Action::ScrollDown);
    assert_eq!(t.handle(&Action::Cancel), Outcome::Close(Write::Seen));
    let mut t = first();
    t.handle(&Action::ScrollDown);
    assert_eq!(
        t.handle(&Action::Terminal(TermCmd::KeepAuto)),
        Outcome::Close(Write::Seen)
    );
    // The palette and quit pass through.
    let mut t = first();
    assert_eq!(
        t.handle(&Action::CommandPalette),
        Outcome::Run(Action::CommandPalette)
    );
}

#[test]
fn mouse_select_and_double_click_use() {
    let mut t = first();
    assert_eq!(
        t.handle(&Action::Terminal(TermCmd::Select(TerminalId::Foot))),
        Outcome::Open
    );
    assert_eq!(t.cursor, TerminalId::Foot);
    assert_eq!(
        t.handle(&Action::Terminal(TermCmd::UseRow(TerminalId::Konsole))),
        Outcome::Close(Write::Choice(
            TerminalSetting::Fixed(TerminalId::Konsole),
            MultiplexerSetting::Fixed(Multiplexer::Tmux)
        ))
    );
}

#[test]
fn boxes_are_exclusive_and_tab_reaches_them() {
    let mut t = first();
    t.handle(&Action::Terminal(TermCmd::Toggle(Multiplexer::Zellij)));
    assert_eq!(t.multiplexer, Some(Multiplexer::Zellij));
    // Tab: list → tmux → zellij → screen → Use → Keep auto → list.
    let mut t = first();
    t.handle(&Action::FocusNext);
    assert_eq!(t.focus, Focus::Box(Multiplexer::Tmux));
    assert_eq!(t.handle(&Action::Confirm), Outcome::Open);
    assert_eq!(t.multiplexer, None, "Enter on a box ticks it");
    for _ in 0..3 {
        t.handle(&Action::FocusNext);
    }
    assert_eq!(t.focus, Focus::Use);
    t.handle(&Action::FocusNext);
    assert_eq!(t.focus, Focus::KeepAuto);
    assert_eq!(t.handle(&Action::Confirm), Outcome::Close(Write::Seen));
    let mut t = first();
    t.handle(&Action::FocusPrev);
    assert_eq!(t.focus, Focus::KeepAuto);
}

#[test]
fn moves_clamp_and_scroll_the_window() {
    let mut t = first();
    t.laid_out(5);
    t.handle(&Action::ScrollBottom);
    assert_eq!(t.cursor, TerminalId::Other);
    assert_eq!(t.scroll, TerminalId::ALL.len() - 5);
    t.handle(&Action::ScrollDown);
    assert_eq!(t.cursor, TerminalId::Other);
    t.handle(&Action::ScrollTop);
    assert_eq!(t.cursor, TerminalId::Kitty);
    assert_eq!(t.scroll, 0);
    t.handle(&Action::PageDown);
    assert_eq!(t.cursor.index(), 4);
}

#[test]
fn a_reopen_starts_at_the_current_value_and_writes_only_changes() {
    let mut t = TerminalChoice::new(
        kitty_in_tmux(),
        TerminalSetting::Fixed(TerminalId::Xterm),
        MultiplexerSetting::None,
        false,
    );
    assert_eq!(t.cursor, TerminalId::Xterm);
    assert_eq!(t.multiplexer, None);
    assert_eq!(t.auto_label(), "[ Use auto ]");
    // Unchanged: nothing to write; Esc changes nothing.
    assert_eq!(t.use_write(), Write::Nothing);
    assert_eq!(t.cancel_write(), Write::Nothing);
    // Back to the detected row and box: auto again.
    t.handle(&Action::Terminal(TermCmd::Select(TerminalId::Kitty)));
    t.handle(&Action::Terminal(TermCmd::Toggle(Multiplexer::Tmux)));
    assert_eq!(
        t.use_write(),
        Write::Choice(TerminalSetting::Auto, MultiplexerSetting::Auto)
    );
    assert_eq!(
        t.handle(&Action::Terminal(TermCmd::KeepAuto)),
        Outcome::Close(Write::Choice(
            TerminalSetting::Auto,
            MultiplexerSetting::Auto
        ))
    );
    // A reopen while auto: Keep auto writes nothing.
    let t = TerminalChoice::new(
        kitty_in_tmux(),
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
        false,
    );
    assert_eq!(t.auto_write(), Write::Nothing);
    assert_eq!(t.use_write(), Write::Nothing);
}

#[test]
fn sets_parts_name_capabilities_not_chords() {
    assert_eq!(
        sets_parts(TerminalId::Kitty),
        ["modified keys work", "pictures: kitty", "colour: truecolor"]
    );
    assert_eq!(
        sets_parts(TerminalId::LinuxConsole),
        [
            "alternate keys first",
            "pictures: half blocks",
            "colour: 16",
            "plain glyphs"
        ]
    );
    assert!(sets_parts(TerminalId::Other).is_empty());
}

/// The "This sets" forms get shorter and the shortest fits any dialog
/// (54 cells at 60 columns) for every terminal.
#[test]
fn sets_forms_shrink_to_the_bare_topics() {
    let [long, medium, short] = sets_forms(TerminalId::Kitty);
    assert_eq!(
        long,
        "This sets: modified keys work · pictures: kitty · colour: truecolor"
    );
    assert_eq!(
        medium,
        "This sets: modified keys · kitty pictures · truecolor"
    );
    assert_eq!(short, "This sets: keys · pictures · colour");
    for t in TerminalId::ALL {
        let forms = sets_forms(t);
        assert!(forms.windows(2).all(|w| w[0].len() >= w[1].len()), "{t:?}");
        assert!(forms[2].chars().count() <= 54, "{t:?}");
    }
    assert_eq!(sets_forms(TerminalId::Other)[2], "This sets: nothing");
}

/// The second button follows how the step was opened (QA-1703): `Skip` on
/// the first start, `Use auto` on a reopen even while auto.
#[test]
fn the_second_button_follows_how_it_was_opened() {
    let reopen = TerminalChoice::new(
        kitty_in_tmux(),
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
        false,
    );
    assert_eq!(reopen.auto_label(), "[ Use auto ]");
    assert_eq!(first().auto_label(), "[ Skip ]");
}
