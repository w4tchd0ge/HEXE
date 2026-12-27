use super::*;
use proptest::prelude::*;

fn at() -> String {
    "14:41".to_owned()
}

#[test]
fn only_warnings_and_errors_are_kept() {
    let mut m = Messages::default();
    m.record("saved", ToastLevel::Success, at());
    m.record("hint", ToastLevel::Info, at());
    assert!(m.is_empty());
    m.record("careful", ToastLevel::Warn, at());
    assert_eq!(m.unread(), Some((1, ToastLevel::Warn)));
    m.record("broken", ToastLevel::Error, at());
    assert_eq!(m.unread(), Some((2, ToastLevel::Error)));
    let texts: Vec<&str> = m.newest_first().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["broken", "careful"]);
}

#[test]
fn a_flood_stays_bounded_in_number_and_size() {
    let mut m = Messages::default();
    for i in 0..10_000 {
        m.record(
            &format!("{i} {}", "long words ".repeat(5_000)),
            ToastLevel::Error,
            at(),
        );
    }
    assert_eq!(m.len(), MAX_MESSAGES);
    assert!(m.newest_first().all(|m| m.text.chars().count() <= MAX_TEXT));
}

#[test]
fn the_same_message_again_counts_and_is_news() {
    let mut m = Messages::default();
    m.record("down", ToastLevel::Error, "14:00".into());
    m.mark_read();
    assert_eq!(m.unread(), None);
    m.record("down", ToastLevel::Error, "14:05".into());
    assert_eq!(m.len(), 1);
    let last = m.get(0).unwrap();
    assert_eq!((last.times, last.at.as_str()), (2, "14:05"));
    assert_eq!(m.unread(), Some((1, ToastLevel::Error)));
}

#[test]
fn hostile_text_is_masked_and_escaped() {
    let mut m = Messages::default();
    m.record(
        "refused: token=abc123\n\u{1b}[31mred\u{202e}",
        ToastLevel::Error,
        at(),
    );
    let text = &m.get(0).unwrap().text;
    assert!(!text.contains("abc123"), "{text}");
    assert!(
        !text.chars().any(|c| c.is_control() || c == '\u{202e}'),
        "{text}"
    );
}

#[test]
fn a_new_row_moves_neither_the_selection_nor_a_scrolled_list() {
    let mut p = MessagesPanel::default();
    p.row_added(1, 5);
    assert_eq!((p.selected, p.top), (0, 0), "the first message");
    p.step(2, 20, 5);
    p.row_added(21, 5);
    assert_eq!((p.selected, p.top), (3, 0));
    p.step(isize::MAX / 2, 21, 5);
    p.row_added(21, 5);
    assert_eq!((p.selected, p.top), (20, 16), "the oldest one fell out");
    p.step(-6, 21, 5);
    p.row_added(22, 5);
    assert_eq!((p.selected, p.top), (15, 15));
}

#[test]
fn the_selection_stays_in_the_list_and_in_view() {
    let mut p = MessagesPanel::default();
    p.step(1, 0, 5);
    assert_eq!((p.selected, p.top), (0, 0));
    p.step(isize::MAX / 2, 20, 5);
    assert_eq!((p.selected, p.top), (19, 15));
    p.step(isize::MIN / 2, 20, 5);
    assert_eq!((p.selected, p.top), (0, 0));
}

proptest! {
    #[test]
    fn any_text_is_kept_without_a_panic(s in any::<String>()) {
        let mut m = Messages::default();
        m.record(&s, ToastLevel::Warn, at());
        for m in m.newest_first() {
            prop_assert!(m.text.chars().count() <= MAX_TEXT);
            prop_assert!(!m.text.chars().any(char::is_control));
        }
    }
}
