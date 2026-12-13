//! SC3 surfaces in 16 colours and `none` (UX sign-off item 2): the
//! `listening` row and its hint row, the `! late` chip at 120 and 80
//! columns. Words carry every state; colour is never the only carrier.

use super::q5_tests::lens_app_with;
use super::sc3_ux_tests::{late, now_ms, task};
use crate::theme::Depth;

fn listening() -> super::Scanner {
    task(|t| t.listen_until_ms = Some(now_ms() + 90_000))
}

#[test]
fn listening_and_hint_rows_in_c16_and_none() {
    for (depth, name) in [
        (Depth::C16, "sc3d_listening_120x30_c16"),
        (Depth::None, "sc3d_listening_120x30_none"),
    ] {
        let mut app = lens_app_with(listening(), 120, 30, false);
        app.settle();
        let styled = app.styled_at(depth);
        assert!(
            styled.contains("inconclusive · listening 2m"),
            "{name}: state word:\n{styled}"
        );
        assert!(
            styled.contains("Out-of-band checks listen for 10 min after a scan."),
            "{name}: hint row:\n{styled}"
        );
        insta::assert_snapshot!(name, styled);
    }
}

#[test]
fn late_chip_in_c16_and_none_at_120_and_80() {
    for (depth, w, h, name) in [
        (Depth::C16, 120, 30, "sc3d_late_120x30_c16"),
        (Depth::None, 120, 30, "sc3d_late_120x30_none"),
        (Depth::C16, 80, 24, "sc3d_late_80x24_c16"),
        (Depth::None, 80, 24, "sc3d_late_80x24_none"),
    ] {
        let mut app = lens_app_with(late(), w, h, false);
        app.settle();
        let styled = app.styled_at(depth);
        assert!(styled.contains("1 late"), "{name}: title legend:\n{styled}");
        assert!(
            styled.contains("! late"),
            "{name}: the word, not colour:\n{styled}"
        );
        insta::assert_snapshot!(name, styled);
    }
}
