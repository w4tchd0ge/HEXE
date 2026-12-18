//! The input choke point: every terminal event becomes at most one
//! [`Action`] here, and nowhere else.
//!
//! Keys go through the [`Keymap`] along the focus chain of [`Context`]s
//! (innermost first, `global` implicit); unbound keys become [`Action::Key`]
//! for text-entry widgets. Mouse events go through the
//! last frame's [`HitMap`] and the [`ClickTracker`]. Paste, resize and focus
//! changes map one-to-one.
//!
//! While the keymap editor waits for a new chord (J2, `capture`), keys skip
//! the keymap and arrive as [`Action::CapturedKey`] with what the terminal
//! delivered, so `Ctrl+Q` can be bound instead of quitting.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::action::{Action, CapturedKey};
use crate::hit::{ClickTracker, Clock, HitMap};
use crate::keymap::{Context, KeyChord, Keymap};

/// Translates one terminal event into an action (`None` = ignore).
///
/// Key `Repeat` events act like `Press` (held keys auto-repeat, as they do
/// as repeated presses without the kitty event types); `Release` events
/// are ignored, and so is a modifier or lock key on its own (reported only
/// with the kitty flags, see [`is_modifier_only`]). With `capture` a key is
/// not looked up: it becomes [`Action::CapturedKey`] (repeats are dropped
/// then, so a held key is one capture).
pub fn translate<C: Clock>(
    event: Event,
    keymap: &Keymap,
    chain: &[Context],
    hits: &HitMap,
    clicks: &mut ClickTracker<C>,
    capture: bool,
) -> Option<Action> {
    match event {
        Event::Key(key) => key_action(&key, keymap, chain, capture),
        Event::Mouse(mouse) => clicks.translate(&mouse, hits),
        Event::Paste(text) => Some(Action::Paste(text)),
        Event::Resize(width, height) => Some(Action::Resize { width, height }),
        Event::FocusGained => Some(Action::FocusChanged(true)),
        Event::FocusLost => Some(Action::FocusChanged(false)),
    }
}

/// The action of one key event (see [`translate`]).
pub fn key_action(
    key: &KeyEvent,
    keymap: &Keymap,
    chain: &[Context],
    capture: bool,
) -> Option<Action> {
    if key.kind == KeyEventKind::Release || is_modifier_only(key) {
        return None;
    }
    if capture {
        if key.kind == KeyEventKind::Repeat {
            return None;
        }
        return Some(Action::CapturedKey(CapturedKey {
            chord: KeyChord::from_key_event(key),
            raw: describe(key),
        }));
    }
    let chord = KeyChord::from_key_event(key)?;
    Some(
        keymap
            .lookup(chain, &chord)
            .cloned()
            .unwrap_or(Action::Key(chord)),
    )
}

/// A modifier (Ctrl, Shift, Alt, Super, AltGr, …) or lock key pressed or
/// released on its own. The kitty protocol reports these with all keys as
/// escape codes (`terminal::KEYBOARD_FLAGS`); they reach the input layer
/// as events but map to no action: not a dead key, not a capture (holding
/// Ctrl before the K of a chord being captured must not capture Ctrl), not
/// a tip dismissal or a tutorial step.
pub fn is_modifier_only(key: &KeyEvent) -> bool {
    matches!(
        key.code,
        KeyCode::Modifier(_) | KeyCode::CapsLock | KeyCode::NumLock | KeyCode::ScrollLock
    )
}

/// What the terminal reported for `key`, as crossterm decoded it: the key
/// code (a character quoted, control and invisible ones escaped) plus the
/// modifier flags (`'I' + Ctrl+Shift`, `Tab`, `F5`).
pub fn describe(key: &KeyEvent) -> String {
    let code = match key.code {
        KeyCode::Char(c) => format!("'{}'", c.escape_debug()),
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Modifier(m) => format!("{m:?}"),
        KeyCode::Media(m) => format!("{m:?}"),
        other => format!("{other:?}"),
    };
    let names = [
        (KeyModifiers::CONTROL, "Ctrl"),
        (KeyModifiers::ALT, "Alt"),
        (KeyModifiers::SHIFT, "Shift"),
        (KeyModifiers::SUPER, "Super"),
        (KeyModifiers::HYPER, "Hyper"),
        (KeyModifiers::META, "Meta"),
    ];
    let mods: Vec<&str> = names
        .iter()
        .filter(|(m, _)| key.modifiers.contains(*m))
        .map(|(_, n)| *n)
        .collect();
    if mods.is_empty() {
        code
    } else {
        format!("{code} + {}", mods.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hit::tests::FakeClock;
    use crate::hit::{ClickConfig, HitTarget};
    use crate::tools::tab::TabId;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyEventState, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::layout::Rect;

    fn defaults() -> Keymap {
        match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        }
    }

    fn key(code: KeyCode, m: KeyModifiers, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent::new_with_kind_and_state(
            code,
            m,
            kind,
            KeyEventState::empty(),
        ))
    }

    fn run(event: Event, ctx: Context) -> Option<Action> {
        run_chain(event, &[ctx])
    }

    fn run_chain(event: Event, chain: &[Context]) -> Option<Action> {
        let mut clicks = ClickTracker::new(FakeClock::new(), ClickConfig::default());
        translate(
            event,
            &defaults(),
            chain,
            &HitMap::new(),
            &mut clicks,
            false,
        )
    }

    /// J2: in capture mode a key is never looked up (Ctrl+Q does not
    /// quit), repeats and releases are dropped, and the raw report is kept.
    #[test]
    fn capture_mode_skips_the_keymap() {
        let mut clicks = ClickTracker::new(FakeClock::new(), ClickConfig::default());
        let km = defaults();
        let ev = key(
            KeyCode::Char('q'),
            KeyModifiers::CONTROL,
            KeyEventKind::Press,
        );
        let got = translate(ev, &km, &[], &HitMap::new(), &mut clicks, true);
        assert_eq!(
            got,
            Some(Action::CapturedKey(CapturedKey {
                chord: "ctrl+q".parse().ok(),
                raw: "'q' + Ctrl".into(),
            }))
        );
        for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
            let ev = key(KeyCode::Char('q'), KeyModifiers::CONTROL, kind);
            assert_eq!(
                translate(ev, &km, &[], &HitMap::new(), &mut clicks, true),
                None
            );
        }
        // A legacy Ctrl+I is Tab: the capture says so.
        let ev = key(KeyCode::Tab, KeyModifiers::NONE, KeyEventKind::Press);
        let Some(Action::CapturedKey(c)) =
            translate(ev, &km, &[], &HitMap::new(), &mut clicks, true)
        else {
            panic!("not captured");
        };
        assert_eq!(c.raw, "Tab");
        assert_eq!(c.chord, "tab".parse().ok());
        // A bare modifier (kitty reports them with all keys as escape
        // codes) is not captured: Ctrl held before the K of `ctrl+k` would
        // otherwise be the capture.
        for code in [
            KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftShift),
            KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftControl),
            KeyCode::Modifier(crossterm::event::ModifierKeyCode::RightControl),
            KeyCode::CapsLock,
        ] {
            let ev = key(code, KeyModifiers::CONTROL, KeyEventKind::Press);
            assert_eq!(
                translate(ev, &km, &[], &HitMap::new(), &mut clicks, true),
                None,
                "{code:?}"
            );
        }
        // Control characters are escaped, never echoed raw.
        let ev = key(
            KeyCode::Char('\u{1b}'),
            KeyModifiers::NONE,
            KeyEventKind::Press,
        );
        let Some(Action::CapturedKey(c)) =
            translate(ev, &km, &[], &HitMap::new(), &mut clicks, true)
        else {
            panic!("not captured");
        };
        assert_eq!(c.raw, "'\\u{1b}'");
    }

    #[test]
    fn press_and_repeat_translate_release_is_ignored() {
        let c = KeyModifiers::CONTROL;
        for kind in [KeyEventKind::Press, KeyEventKind::Repeat] {
            assert_eq!(
                run(key(KeyCode::Char('q'), c, kind), Context::Global),
                Some(Action::Quit)
            );
        }
        assert_eq!(
            run(
                key(KeyCode::Char('q'), c, KeyEventKind::Release),
                Context::Global
            ),
            None
        );
    }

    /// `hexe launch` turns on event types and all keys as escape codes:
    /// Ctrl alone (left and right, press, repeat, release) and the lock
    /// keys reach the input layer but are no action in any context, and a
    /// release of any key is never one. A press and a repeat of the same
    /// chord fire the same action (a held key auto-repeats, as it did as
    /// repeated presses before).
    #[test]
    fn modifier_keys_alone_and_releases_map_to_nothing() {
        use crossterm::event::ModifierKeyCode as M;
        let codes = [
            KeyCode::Modifier(M::LeftControl),
            KeyCode::Modifier(M::RightControl),
            KeyCode::Modifier(M::LeftShift),
            KeyCode::Modifier(M::IsoLevel3Shift),
            KeyCode::CapsLock,
            KeyCode::NumLock,
        ];
        let kinds = [
            KeyEventKind::Press,
            KeyEventKind::Repeat,
            KeyEventKind::Release,
        ];
        for ctx in Context::ALL {
            for code in codes {
                for kind in kinds {
                    for m in [KeyModifiers::CONTROL, KeyModifiers::NONE] {
                        assert_eq!(run(key(code, m, kind), ctx), None, "[{ctx}] {code:?}");
                    }
                }
            }
            for (code, m) in [
                (KeyCode::Char('q'), KeyModifiers::CONTROL),
                (KeyCode::Char('a'), KeyModifiers::NONE),
                (KeyCode::Enter, KeyModifiers::NONE),
                (KeyCode::Esc, KeyModifiers::NONE),
                (KeyCode::Tab, KeyModifiers::NONE),
                (KeyCode::Backspace, KeyModifiers::NONE),
            ] {
                assert_eq!(run(key(code, m, KeyEventKind::Release), ctx), None);
                assert_eq!(
                    run(key(code, m, KeyEventKind::Press), ctx),
                    run(key(code, m, KeyEventKind::Repeat), ctx),
                    "[{ctx}] {code:?}"
                );
            }
        }
        assert!(is_modifier_only(&KeyEvent::new(
            KeyCode::Modifier(M::RightControl),
            KeyModifiers::CONTROL
        )));
        assert!(!is_modifier_only(&KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::CONTROL
        )));
    }

    /// QA (launch review): raw kitty flags 31 bytes through the decoder and
    /// the real keymap. A release, a repeat-less modifier, a lone lock key
    /// is never an action (in any context, also under capture); Ctrl+Q on a
    /// Russian layout still quits; Esc as `CSI 27 u` still cancels a
    /// capture; a held key repeats its action.
    #[test]
    fn flags_31_bytes_through_the_keymap() {
        use crate::terminal::decode::Decoder;
        let decode = |bytes: &[u8]| Decoder::default().feed(bytes, false);
        let km = defaults();
        let mut clicks = ClickTracker::new(FakeClock::new(), ClickConfig::default());
        let mut act = |bytes: &[u8], ctx: Context, capture: bool| -> Vec<Action> {
            decode(bytes)
                .into_iter()
                .filter_map(|e| translate(e, &km, &[ctx], &HitMap::new(), &mut clicks, capture))
                .collect()
        };
        let inert: &[&[u8]] = &[
            b"\x1b[113;5:3u",   // ctrl+q release
            b"\x1b[13;1:3u",    // enter release
            b"\x1b[27;1:3u",    // esc release
            b"\x1b[15;1:3~",    // f5 release
            b"\x1b[57442;5u",   // left ctrl
            b"\x1b[57448;5:3u", // right ctrl release
            b"\x1b[57441;2u",   // left shift
            b"\x1b[57443;3u",   // left alt
            b"\x1b[57444;9u",   // left super
            b"\x1b[57453u",     // AltGr
            b"\x1b[57358;65u",  // caps lock
            b"\x1b[57360;129u", // num lock
        ];
        for ctx in Context::ALL {
            for bytes in inert {
                assert_eq!(act(bytes, ctx, false), vec![], "[{ctx}] {bytes:?}");
                assert_eq!(act(bytes, ctx, true), vec![], "capture {bytes:?}");
            }
        }
        assert_eq!(act(b"\x1b[113;5u", Context::Global, false), [Action::Quit]);
        assert_eq!(
            act(b"\x1b[1081::113;5u", Context::Global, false),
            [Action::Quit],
            "ctrl+й (Russian layout) is ctrl+q"
        );
        // Repeat acts like a press (held key), outside capture only.
        assert_eq!(
            act(b"\x1b[113;5:2u", Context::Global, false),
            [Action::Quit]
        );
        assert_eq!(act(b"\x1b[113;5:2u", Context::Global, true), vec![]);
        // Capture: Ctrl held first, then K: one capture, of ctrl+k; Esc as
        // CSI u is the esc chord the capture cancels on.
        let got = act(
            b"\x1b[57442;5u\x1b[107;5u\x1b[107;5:3u\x1b[57442;1:3u",
            Context::Global,
            true,
        );
        let want: Option<KeyChord> = "ctrl+k".parse().ok();
        assert!(
            matches!(got.as_slice(), [Action::CapturedKey(c)] if c.chord == want),
            "{got:?}"
        );
        let got = act(b"\x1b[27u", Context::Global, true);
        let esc: Option<KeyChord> = "esc".parse().ok();
        assert!(
            matches!(got.as_slice(), [Action::CapturedKey(c)] if c.chord == esc),
            "{got:?}"
        );
    }

    #[test]
    fn unbound_keys_become_key_actions() {
        let ev = key(KeyCode::Char('q'), KeyModifiers::NONE, KeyEventKind::Press);
        assert!(matches!(run(ev, Context::Global), Some(Action::Key(_))));
        // A global `?` does not reach into the editor.
        let ev = key(KeyCode::Char('?'), KeyModifiers::NONE, KeyEventKind::Press);
        assert_eq!(run(ev.clone(), Context::Global), Some(Action::Help));
        assert!(matches!(run(ev, Context::Editor), Some(Action::Key(_))));
    }

    /// QA-CQ2-T2: `Alt+;` as a legacy terminal sends it (`ESC ;`, decoded
    /// to Alt + `;`) opens the Space menu from a list and from an editor,
    /// read-only or not: the editor never sees it as a typed `;`.
    #[test]
    fn legacy_alt_semicolon_opens_the_space_menu_everywhere() {
        let space = Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu);
        let ev = key(KeyCode::Char(';'), KeyModifiers::ALT, KeyEventKind::Press);
        for chain in [
            &[Context::Global][..],
            &[Context::List, Context::History, Context::Proxy],
            &[Context::Editor, Context::Proxy],
            &[Context::Editor, Context::Recast],
            &[
                Context::TextInput,
                Context::List,
                Context::History,
                Context::Proxy,
            ],
        ] {
            assert_eq!(
                run_chain(ev.clone(), chain),
                Some(space.clone()),
                "{chain:?}"
            );
        }
    }

    #[test]
    fn shifted_punctuation_reaches_recast_history() {
        let ctrl = KeyModifiers::CONTROL;
        let shift = KeyModifiers::SHIFT;
        for ev in [
            key(KeyCode::Char('.'), ctrl | shift, KeyEventKind::Press),
            key(KeyCode::Char('>'), ctrl, KeyEventKind::Press),
            key(KeyCode::Char('>'), KeyModifiers::ALT, KeyEventKind::Press),
        ] {
            assert_eq!(run(ev, Context::Recast), Some(Action::RecastHistoryNext));
        }
        for ev in [
            key(KeyCode::Char(','), ctrl | shift, KeyEventKind::Press),
            key(KeyCode::Char('<'), ctrl, KeyEventKind::Press),
            key(KeyCode::Char('<'), KeyModifiers::ALT, KeyEventKind::Press),
        ] {
            assert_eq!(run(ev, Context::Recast), Some(Action::RecastHistoryPrev));
        }
        // From the request editor too (editor > recast), both spellings.
        let chain = [Context::Editor, Context::Recast];
        for (code, mods, want) in [
            ('.', ctrl | shift, Action::RecastHistoryNext),
            ('>', ctrl, Action::RecastHistoryNext),
            (',', ctrl | shift, Action::RecastHistoryPrev),
            ('<', ctrl, Action::RecastHistoryPrev),
        ] {
            let ev = key(KeyCode::Char(code), mods, KeyEventKind::Press);
            assert_eq!(run_chain(ev, &chain), Some(want), "{code} {mods:?}");
        }
    }

    /// `Ctrl+Shift+,` / `Ctrl+Shift+.` are Recast history's primary keys:
    /// declared first, so listed first in help and the palette.
    #[test]
    fn ctrl_shift_comma_dot_are_the_primary_history_keys() {
        let km = defaults();
        let chain = [Context::Editor, Context::Recast];
        for (action, first) in [
            (Action::RecastHistoryPrev, "ctrl+shift+,"),
            (Action::RecastHistoryNext, "ctrl+shift+."),
        ] {
            let want: Option<KeyChord> = first.parse().ok();
            assert_eq!(
                km.bindings_for(&action, &chain).first().copied(),
                want,
                "{action:?}"
            );
        }
    }

    #[test]
    fn non_key_events_map_one_to_one() {
        assert_eq!(
            run(Event::Paste("abc".into()), Context::Global),
            Some(Action::Paste("abc".into()))
        );
        assert_eq!(
            run(Event::Resize(80, 24), Context::Global),
            Some(Action::Resize {
                width: 80,
                height: 24
            })
        );
        assert_eq!(
            run(Event::FocusLost, Context::Global),
            Some(Action::FocusChanged(false))
        );
    }

    #[test]
    fn text_entry_keeps_typing_keys_but_inherits_chords() {
        let n = KeyModifiers::NONE;
        let s = KeyModifiers::SHIFT;
        let p = KeyEventKind::Press;
        // Typing keys stay with the widget even where [global] binds them.
        for (code, m) in [
            (KeyCode::Char('?'), n),
            (KeyCode::Char('?'), s),
            (KeyCode::Char('A'), s),
            (KeyCode::Char(' '), n),
            (KeyCode::Enter, n),
            (KeyCode::Backspace, n),
            (KeyCode::Insert, n),
        ] {
            for ctx in [Context::Editor, Context::Palette] {
                let got = run(key(code, m, p), ctx);
                // The palette binds enter itself; everything else is input.
                if ctx == Context::Palette && code == KeyCode::Enter {
                    assert_eq!(got, Some(Action::Confirm));
                } else {
                    assert!(
                        matches!(got, Some(Action::Key(_))),
                        "[{ctx}] {code:?}: {got:?}"
                    );
                }
            }
        }
        // Non-typing keys still reach [global].
        for (code, m, want) in [
            (KeyCode::Esc, n, Action::Cancel),
            (KeyCode::Tab, n, Action::FocusNext),
            (KeyCode::BackTab, s, Action::FocusPrev),
            (KeyCode::F(1), n, Action::Help),
            (KeyCode::Char('q'), KeyModifiers::CONTROL, Action::Quit),
        ] {
            assert_eq!(run(key(code, m, p), Context::Editor), Some(want));
        }
    }

    #[test]
    fn focus_chains_end_to_end() {
        use Context::*;
        let press = |code, m| key(code, m, KeyEventKind::Press);
        let ctrl = KeyModifiers::CONTROL;
        let n = KeyModifiers::NONE;
        assert_eq!(
            run_chain(press(KeyCode::Char(' '), ctrl), &[Editor, Recast]),
            Some(Action::CastRequest)
        );
        assert!(matches!(
            run_chain(press(KeyCode::Char('?'), n), &[Editor, Recast]),
            Some(Action::Key(_))
        ));
        for chain in [&[List, Proxy][..], &[Editor, Proxy]] {
            assert_eq!(
                run_chain(press(KeyCode::Char('t'), ctrl), chain),
                Some(Action::ToggleIntercept),
                "{chain:?}"
            );
        }
        for c in ['j', '?'] {
            assert!(
                matches!(
                    run_chain(press(KeyCode::Char(c), n), &[TextInput, List, Proxy]),
                    Some(Action::Key(_))
                ),
                "{c}"
            );
        }
        assert_eq!(
            run_chain(press(KeyCode::Char('q'), ctrl), &[Palette]),
            Some(Action::Quit)
        );
    }

    #[test]
    fn mouse_resolves_through_hit_map() {
        let mut hits = HitMap::new();
        hits.push(
            Rect::new(0, 0, 5, 1),
            HitTarget::Button(Box::new(Action::SelectTab(TabId(3)))),
        );
        let mut clicks = ClickTracker::new(FakeClock::new(), ClickConfig::default());
        let ev = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            translate(ev, &defaults(), &[], &hits, &mut clicks, false),
            Some(Action::SelectTab(TabId(3)))
        );
    }

    mod fuzz {
        use super::*;
        use crate::tools::tab::TabId;
        use crossterm::event::{MediaKeyCode, ModifierKeyCode};
        use proptest::prelude::*;

        fn arb_code() -> impl Strategy<Value = KeyCode> {
            prop_oneof![
                any::<char>().prop_map(KeyCode::Char),
                (0u8..0x80).prop_map(|b| KeyCode::Char(char::from(b))),
                any::<u8>().prop_map(KeyCode::F),
                proptest::sample::select(vec![
                    KeyCode::Backspace,
                    KeyCode::Enter,
                    KeyCode::Left,
                    KeyCode::Right,
                    KeyCode::Up,
                    KeyCode::Down,
                    KeyCode::Home,
                    KeyCode::End,
                    KeyCode::PageUp,
                    KeyCode::PageDown,
                    KeyCode::Tab,
                    KeyCode::BackTab,
                    KeyCode::Delete,
                    KeyCode::Insert,
                    KeyCode::Null,
                    KeyCode::Esc,
                    KeyCode::CapsLock,
                    KeyCode::ScrollLock,
                    KeyCode::NumLock,
                    KeyCode::PrintScreen,
                    KeyCode::Pause,
                    KeyCode::Menu,
                    KeyCode::KeypadBegin,
                    KeyCode::Media(MediaKeyCode::Play),
                    KeyCode::Modifier(ModifierKeyCode::LeftShift),
                    KeyCode::Modifier(ModifierKeyCode::RightMeta),
                ]),
            ]
        }

        fn arb_kind() -> impl Strategy<Value = KeyEventKind> {
            proptest::sample::select(vec![
                KeyEventKind::Press,
                KeyEventKind::Repeat,
                KeyEventKind::Release,
            ])
        }

        fn arb_mouse_kind() -> impl Strategy<Value = MouseEventKind> {
            let button = proptest::sample::select(vec![
                MouseButton::Left,
                MouseButton::Right,
                MouseButton::Middle,
            ]);
            prop_oneof![
                button.clone().prop_map(MouseEventKind::Down),
                button.clone().prop_map(MouseEventKind::Up),
                button.prop_map(MouseEventKind::Drag),
                proptest::sample::select(vec![
                    MouseEventKind::Moved,
                    MouseEventKind::ScrollUp,
                    MouseEventKind::ScrollDown,
                    MouseEventKind::ScrollLeft,
                    MouseEventKind::ScrollRight,
                ]),
            ]
        }

        fn arb_event() -> impl Strategy<Value = Event> {
            let mods = any::<u8>().prop_map(KeyModifiers::from_bits_truncate);
            let state = any::<u8>().prop_map(KeyEventState::from_bits_truncate);
            prop_oneof![
                4 => (arb_code(), mods.clone(), arb_kind(), state).prop_map(|(c, m, k, s)| {
                    Event::Key(KeyEvent::new_with_kind_and_state(c, m, k, s))
                }),
                4 => (arb_mouse_kind(), any::<u16>(), any::<u16>(), mods).prop_map(
                    |(kind, column, row, modifiers)| {
                        Event::Mouse(MouseEvent { kind, column, row, modifiers })
                    }
                ),
                1 => ".{0,64}".prop_map(Event::Paste),
                1 => (any::<u16>(), any::<u16>()).prop_map(|(w, h)| Event::Resize(w, h)),
                1 => any::<bool>().prop_map(|f| if f { Event::FocusGained } else { Event::FocusLost }),
            ]
        }

        proptest! {
            /// Any sequence of terminal events, in any context, against a
            /// non-trivial hit map: translate never panics, releases never
            /// act, and every unbound key is a canonical chord.
            #[test]
            fn translate_never_panics(
                events in proptest::collection::vec((arb_event(), 0u64..600), 1..40),
                chain in proptest::collection::vec(
                    proptest::sample::select(Context::ALL.to_vec()),
                    0..4,
                ),
            ) {
                let km = defaults();
                let mut hits = HitMap::new();
                hits.push(Rect::new(0, 0, u16::MAX, 1), HitTarget::Button(Box::new(Action::SelectTab(TabId(0)))));
                hits.push(Rect::new(10, 0, 5, 3), HitTarget::Button(Box::new(Action::Quit)));
                hits.push(Rect::new(u16::MAX - 1, u16::MAX - 1, 1, 1), HitTarget::Button(Box::new(Action::SelectTab(TabId(7)))));
                let clock = FakeClock::new();
                let mut clicks = ClickTracker::new(clock.clone(), ClickConfig::default());
                for (event, ms) in events {
                    clock.advance(ms);
                    let release = matches!(&event, Event::Key(k) if k.kind == KeyEventKind::Release);
                    let got = translate(event, &km, &chain, &hits, &mut clicks, false);
                    if release {
                        prop_assert_eq!(&got, &None);
                    }
                    if let Some(Action::Key(chord)) = &got {
                        prop_assert_eq!(KeyChord::new(chord.mods, chord.key), *chord);
                        prop_assert_eq!(chord.to_string().parse::<KeyChord>(), Ok(*chord));
                    }
                    if let Some(a) = got {
                        let _ = a.to_string();
                    }
                }
            }
        }
    }
}
