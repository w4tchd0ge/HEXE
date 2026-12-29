//! Vim mode, key by key: the grammar, the undo groups, the bytes.

use hexe_core::http::HttpMessage;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::super::{Editor, EditorOptions, EditorOutcome, Rejection, ViewMode};
use super::*;
use crate::action::Action;
use crate::theme::Theme;

const REQ: &str = "POST /a/b?id=1&q=x%20y HTTP/1.1\r\nHost: shop.test\r\nCookie: sid=abc; t=\"q r\"\r\n\r\n{\"user\": {\"name\": \"anna\", \"n\": [1, 2]}}";

/// The switch on for one test.
struct On;

impl On {
    fn new() -> Self {
        seed(false);
        set(true);
        Self
    }
}

impl Drop for On {
    fn drop(&mut self) {
        seed(false);
    }
}

fn editor(text: impl AsRef<[u8]>) -> Editor {
    Editor::new(HttpMessage::request(text.as_ref().to_vec()))
}

/// Types `keys` (`<esc>`, `<cr>`, `<c-r>` for the named ones); the app's
/// part of undo is done here. The last outcome.
fn keys(ed: &mut Editor, keys: &str) -> EditorOutcome {
    let mut out = EditorOutcome::Handled;
    let mut rest = keys;
    while let Some(c) = rest.chars().next() {
        let named = rest
            .strip_prefix('<')
            .and_then(|r| r.split_once('>'))
            .filter(|(n, _)| n.starts_with("c-") || ["esc", "cr", "bs", "lt"].contains(n));
        let (chord, left) = match named {
            Some(("lt", left)) => ("<".to_owned(), left),
            Some(("cr", left)) => ("enter".to_owned(), left),
            Some(("bs", left)) => ("backspace".to_owned(), left),
            Some((n, left)) => (n.replace("c-", "ctrl+"), left),
            None => {
                let name = match c {
                    ' ' => "space".to_owned(),
                    '+' => "plus".to_owned(),
                    c if c.is_uppercase() => format!("shift+{}", c.to_lowercase()),
                    c => c.to_string(),
                };
                (name, &rest[c.len_utf8()..])
            }
        };
        rest = left;
        let chord: KeyChord = chord.parse().unwrap_or_else(|e| panic!("{chord}: {e}"));
        out = ed.handle(&Action::Key(chord));
        match ed.take_ask() {
            Some(Ask::History { undo, times }) => {
                for _ in 0..times {
                    out = ed.handle(if undo { &Action::Undo } else { &Action::Redo });
                }
            }
            Some(other) => ed.ask_for(other),
            None => {}
        }
    }
    out
}

fn text(ed: &Editor) -> String {
    String::from_utf8_lossy(ed.message().as_bytes()).into_owned()
}

/// `body` typed into with `typed` from offset `at`: the text, `|` where the
/// caret is.
fn run(body: &str, at: usize, typed: &str) -> String {
    let mut ed = editor(body);
    ed.set_cursor(at);
    keys(&mut ed, typed);
    let mut t = text(&ed);
    t.insert(ed.block_at().unwrap_or(ed.cursor()), '|');
    t
}

fn sub(ed: &Editor) -> VimSub {
    ed.vim_sub().unwrap()
}

fn yanked(ed: &Editor) -> String {
    match ed.take_ask() {
        Some(Ask::Copy(b)) => String::from_utf8(b).unwrap(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn hexe_mode_types_and_the_switch_starts_in_normal() {
    seed(false);
    let mut ed = editor("GET / HTTP/1.1\r\n\r\n");
    assert_eq!((ed.vim_sub(), ed.mode_chip()), (None, None));
    keys(&mut ed, "dd");
    assert!(text(&ed).starts_with("ddGET"), "{}", text(&ed));
    let _on = On::new();
    assert_eq!(sub(&ed), VimSub::Normal);
    keys(&mut ed, "0dd");
    assert_eq!(text(&ed), "\r\n");
    set(false);
    assert_eq!(ed.mode_chip().unwrap().text, "HEXE");
    keys(&mut ed, "x");
    assert_eq!(text(&ed), "x\r\n");
}

#[test]
fn sub_modes() {
    let _on = On::new();
    let mut ed = editor(REQ);
    for (typed, want) in [
        ("i", VimSub::Insert),
        ("<esc>", VimSub::Normal),
        ("a", VimSub::Insert),
        ("<c-c>", VimSub::Normal),
        ("v", VimSub::Visual { line: false }),
        ("V", VimSub::Visual { line: true }),
        ("v", VimSub::Visual { line: false }),
        ("v", VimSub::Normal),
        ("V<esc>", VimSub::Normal),
        ("cw", VimSub::Insert),
        ("<esc>", VimSub::Normal),
        ("o", VimSub::Insert),
        ("<esc>", VimSub::Normal),
    ] {
        keys(&mut ed, typed);
        assert_eq!(sub(&ed), want, "after {typed}");
    }
    // Esc in clean Normal is the app's; a pending command is not clean.
    assert!(ed.vim_idle());
    keys(&mut ed, "2d");
    assert!(!ed.vim_idle());
    assert_eq!(ed.mode_chip().unwrap().text, "VIM · NORMAL 2d");
    assert_eq!(ed.handle(&Action::VimNormal), EditorOutcome::Handled);
    assert!(ed.vim_idle());
    assert_eq!(ed.mode_chip().unwrap().text, "VIM · NORMAL");
}

/// A flip of the switch starts every editor over, and ends an insert
/// session it finds open.
#[test]
fn a_flip_starts_over_in_normal() {
    let _on = On::new();
    let mut ed = editor(REQ);
    keys(&mut ed, "ix");
    set(false);
    set(true);
    assert_eq!(sub(&ed), VimSub::Normal);
    keys(&mut ed, "x");
    keys(&mut ed, "u");
    assert!(text(&ed).starts_with("xPOST"), "{}", text(&ed));
}

#[test]
fn motions() {
    let _on = On::new();
    let t = "one two.x\n\nthree\n  four";
    for (at, typed, want) in [
        (0, "w", "one |two.x\n\nthree\n  four"),
        (0, "2w", "one two|.x\n\nthree\n  four"),
        (0, "2W", "one two.x\n|\nthree\n  four"),
        (0, "e", "on|e two.x\n\nthree\n  four"),
        (0, "2E", "one two.|x\n\nthree\n  four"),
        (11, "b", "one two.x\n|\nthree\n  four"),
        (11, "2b", "one two.|x\n\nthree\n  four"),
        (4, "0", "|one two.x\n\nthree\n  four"),
        (0, "$", "one two.|x\n\nthree\n  four"),
        (0, "99l", "one two.|x\n\nthree\n  four"),
        (4, "99h", "|one two.x\n\nthree\n  four"),
        (0, "G", "one two.x\n\nthree\n  |four"),
        (17, "^", "one two.x\n\nthree\n  |four"),
        (17, "gg", "|one two.x\n\nthree\n  four"),
        (0, "3G", "one two.x\n\n|three\n  four"),
        (0, "}", "one two.x\n|\nthree\n  four"),
        (13, "{", "one two.x\n|\nthree\n  four"),
        (0, "ft", "one |two.x\n\nthree\n  four"),
        (0, "tt", "one| two.x\n\nthree\n  four"),
        (8, "Fo", "one tw|o.x\n\nthree\n  four"),
        (8, "To;", "o|ne two.x\n\nthree\n  four"),
        (0, "fo;", "one tw|o.x\n\nthree\n  four"),
        (0, "2fo,", "|one two.x\n\nthree\n  four"),
        (0, "fz", "|one two.x\n\nthree\n  four"),
        (0, "$jj", "one two.x\n\nthre|e\n  four"),
        (17, "<cr>", "one two.x\n\nthree\n  |four"),
        (0, "k", "|one two.x\n\nthree\n  four"),
    ] {
        assert_eq!(run(t, at, typed), want, "{at} {typed}");
    }
    // The last row: down stays.
    assert_eq!(run("a\nbcd", 3, "j"), "a\nb|cd");
}

#[test]
fn operators() {
    let _on = On::new();
    let t = "one two three\nfour\nfive\nsix";
    for (at, typed, want) in [
        (0, "x", "|ne two three\nfour\nfive\nsix"),
        (0, "3x", "| two three\nfour\nfive\nsix"),
        (4, "X", "one|two three\nfour\nfive\nsix"),
        (0, "dw", "|two three\nfour\nfive\nsix"),
        (0, "2dw", "|three\nfour\nfive\nsix"),
        (0, "d2w", "|three\nfour\nfive\nsix"),
        // The last word: the line end stays.
        (8, "dw", "one two| \nfour\nfive\nsix"),
        (4, "de", "one | three\nfour\nfive\nsix"),
        (8, "db", "one |three\nfour\nfive\nsix"),
        (4, "D", "one| \nfour\nfive\nsix"),
        (4, "d0", "|two three\nfour\nfive\nsix"),
        (0, "dtt", "|two three\nfour\nfive\nsix"),
        (0, "dft", "|wo three\nfour\nfive\nsix"),
        (4, "dd", "|four\nfive\nsix"),
        (0, "3dd", "|six"),
        (0, "2d2d", "|"),
        (0, "dj", "|five\nsix"),
        (15, "dk", "|five\nsix"),
        (15, "dgg", "|five\nsix"),
        (14, "dG", "one two three\n|"),
        // Nothing that way: nothing happens.
        (25, "dj", "one two three\nfour\nfive\ns|ix"),
        (0, "dk", "|one two three\nfour\nfive\nsix"),
        (5, "daw", "one |three\nfour\nfive\nsix"),
        (9, "daw", "one tw|o\nfour\nfive\nsix"),
        (5, "diw", "one | three\nfour\nfive\nsix"),
        // `cw` stays off the blank after the word.
        (0, "cwX<esc>", "|X two three\nfour\nfive\nsix"),
        (0, "c2wX<esc>", "|X three\nfour\nfive\nsix"),
        (2, "cwX<esc>", "on|X two three\nfour\nfive\nsix"),
        (5, "ciwX<esc>", "one |X three\nfour\nfive\nsix"),
        (15, "ccX<esc>", "one two three\n|X\nfive\nsix"),
        (15, "SX<esc>", "one two three\n|X\nfive\nsix"),
        (4, "CX<esc>", "one |X\nfour\nfive\nsix"),
        (0, "sX<esc>", "|Xne two three\nfour\nfive\nsix"),
        (0, "rX", "|Xne two three\nfour\nfive\nsix"),
        (0, "3rX", "XX|X two three\nfour\nfive\nsix"),
        (14, "9rX", "one two three\n|four\nfive\nsix"),
        (3, "r<cr>", "one\n|two three\nfour\nfive\nsix"),
        (0, "J", "one two three| four\nfive\nsix"),
        (0, "3J", "one two three four| five\nsix"),
        (26, "J", "one two three\nfour\nfive\nsi|x"),
        (15, "AX<esc>", "one two three\nfour|X\nfive\nsix"),
        (15, "IX<esc>", "one two three\n|Xfour\nfive\nsix"),
        (0, "aX<esc>", "o|Xne two three\nfour\nfive\nsix"),
        (15, "oX<esc>", "one two three\nfour\n|X\nfive\nsix"),
        (15, "OX<esc>", "one two three\n|X\nfour\nfive\nsix"),
        // An unfinished or unknown command is dropped.
        (0, "dzx", "|ne two three\nfour\nfive\nsix"),
        (0, "d<esc>x", "|ne two three\nfour\nfive\nsix"),
    ] {
        assert_eq!(run(t, at, typed), want, "{at} {typed}");
    }
    assert_eq!(run("a\n  )b", 0, "J"), "a|)b");
    assert_eq!(run("a \nb", 0, "J"), "a |b");
    assert_eq!(run("a\n\nb", 0, "J"), "|a\nb");
    assert_eq!(run("a b\n\nc\nd\n\ne", 0, "d}"), "|\nc\nd\n\ne");
    assert_eq!(run("a b\n\nc\nd\n\ne", 2, "d}"), "a| \n\nc\nd\n\ne");
}

#[test]
fn text_objects() {
    let _on = On::new();
    let t = r#"{"a": "x \" y", "b": [1, (2)]}"#;
    for (at, typed, want) in [
        (8, r#"ci"Z<esc>"#, r#"{"a": "|Z", "b": [1, (2)]}"#),
        // Between two strings: the next one.
        (5, r#"di""#, r#"{"a": "|", "b": [1, (2)]}"#),
        (8, r#"da""#, r#"{"a":|, "b": [1, (2)]}"#),
        (24, "di[", r#"{"a": "x \" y", "b": [|]}"#),
        (27, "dib", r#"{"a": "x \" y", "b": [1, (|)]}"#),
        (27, "da]", r#"{"a": "x \" y", "b": |}"#),
        (27, "diB", "{|}"),
        (26, "da<lt>", r#"{"a": "x \" y", "b": [1, (|2)]}"#),
    ] {
        assert_eq!(run(t, at, typed), want, "{at} {typed}");
    }
    // An empty string takes what is typed.
    assert_eq!(run(r#"a "" b"#, 0, r#"ci"x<esc>"#), r#"a "|x" b"#);
}

#[test]
fn visual() {
    let _on = On::new();
    let t = "one two three\nfour\nfive\nsix";
    for (at, typed, want) in [
        (0, "vd", "|ne two three\nfour\nfive\nsix"),
        (0, "ved", "| two three\nfour\nfive\nsix"),
        (4, "vhhx", "on|wo three\nfour\nfive\nsix"),
        // Turning round keeps the glyph it began on.
        (4, "vhhlld", "one |wo three\nfour\nfive\nsix"),
        (0, "v$d", "|\nfour\nfive\nsix"),
        (0, "Vjd", "|five\nsix"),
        (15, "Vkd", "|five\nsix"),
        (2, "vjD", "|five\nsix"),
        (5, "viwcX<esc>", "one |X three\nfour\nfive\nsix"),
        (0, "VcX<esc>", "|X\nfour\nfive\nsix"),
        (0, "verX", "|XXX two three\nfour\nfive\nsix"),
        (12, "vjJ", "one two three| four\nfive\nsix"),
        (0, "VjjJ", "one two three four| five\nsix"),
        (4, "voh", "one| two three\nfour\nfive\nsix"),
        (0, "v3l<esc>", "one| two three\nfour\nfive\nsix"),
    ] {
        assert_eq!(run(t, at, typed), want, "{at} {typed}");
    }
    let mut ed = editor(t);
    ed.set_cursor(4);
    keys(&mut ed, "ve");
    assert_eq!(ed.selected_bytes(), b"two");
    assert_eq!(ed.block_at(), Some(6));
    keys(&mut ed, "V");
    assert_eq!(ed.selected_bytes(), b"one two three\n");
    assert_eq!(ed.mode_chip().unwrap().text, "VIM · VISUAL LINE");
    keys(&mut ed, "j");
    assert_eq!(ed.selected_bytes(), b"one two three\nfour\n");
    // A selection made any other way is Visual too.
    ed.set_selection(hexe_core::http::Span::new(4, 7));
    assert_eq!(sub(&ed), VimSub::Visual { line: false });
    keys(&mut ed, "d");
    assert_eq!(text(&ed), "one  three\nfour\nfive\nsix");
}

#[test]
fn yank_and_put() {
    let _on = On::new();
    let mut ed = editor("one two\r\nthree\r\n\r\nbody");
    keys(&mut ed, "yw");
    assert_eq!(yanked(&ed), "one ");
    keys(&mut ed, "wyy");
    assert_eq!(yanked(&ed), "one two\r\n");
    assert_eq!(ed.cursor(), 4, "yy stays");
    keys(&mut ed, "viwy");
    assert_eq!(yanked(&ed), "two");
    assert_eq!(sub(&ed), VimSub::Normal);
    // The last line gets the line end it has not.
    keys(&mut ed, "Gyy");
    assert_eq!(yanked(&ed), "body\r\n");
    // A delete leaves the clipboard alone.
    keys(&mut ed, "x");
    assert_eq!(ed.take_ask(), None);
    // From here the clipboard is the newer one.
    forget_deleted();

    let put = |body: &str, at: usize, typed: &str, clip: &str| {
        let mut ed = editor(body);
        ed.set_cursor(at);
        keys(&mut ed, typed);
        assert_eq!(ed.take_ask(), Some(Ask::Paste));
        ed.handle(&Action::Paste(clip.to_owned()));
        let mut t = text(&ed);
        t.insert(ed.block_at().unwrap(), '|');
        // One undo step.
        ed.handle(&Action::Undo);
        assert_eq!(text(&ed), body);
        t
    };
    assert_eq!(put("abc", 1, "p", "XY"), "abX|Yc");
    assert_eq!(put("abc", 1, "P", "XY"), "aX|Ybc");
    assert_eq!(put("abc", 2, "2p", "XY"), "abcXYX|Y");
    assert_eq!(put("a\nb", 0, "p", "X\n"), "a\n|X\nb");
    assert_eq!(put("a\nb", 0, "P", "X\n"), "|X\na\nb");
    // Below the last line, which has no line end.
    let lf = "A / B\n\na\nb";
    assert_eq!(put(lf, 9, "p", "X\n"), "A / B\n\na\nb\n|X");
    assert_eq!(put("one two", 0, "viwp", "XY"), "X|Y two");
    // Nothing after the last line end: the lines go there.
    assert_eq!(put("a\n", 2, "p", "X\n"), "a\n|X");
    assert_eq!(put("a\n", 2, "P", "X\n"), "a\n|X");
    // A paste nobody asked for with `p` goes where the caret is.
    let mut ed = editor("abc");
    keys(&mut ed, "ph");
    ed.handle(&Action::Paste("X".into()));
    assert_eq!(text(&ed), "Xabc");
}

/// `d`, `c` and `x` keep what they took for `p`: whole lines as lines.
#[test]
fn deletes_are_put_back() {
    let _on = On::new();
    let t = "one two\nthree\nfour";
    for (at, typed, want) in [
        (0, "ddp", "three\n|one two\nfour"),
        (8, "ddP", "one two\n|three\nfour"),
        (8, "ddkP", "|three\none two\nfour"),
        (0, "xp", "n|oe two\nthree\nfour"),
        (0, "dwP", "one| two\nthree\nfour"),
        // The only line left has no line end to go by: the head's own.
        (0, "2ddp", "four\r\n|one two\nthree"),
        (0, "dd2p", "three\n|one two\none two\nfour"),
        (0, "Vjdp", "four\r\n|one two\nthree"),
        (0, "vedp", " on|etwo\nthree\nfour"),
        (3, "Djp", "one\nthr tw|oee\nfour"),
        (0, "cwX<esc>p", "Xon|e two\nthree\nfour"),
        (8, "ccX<esc>p", "one two\nX\n|three\nfour"),
        (3, "CX<esc>jp", "oneX\nthre tw|oe\nfour"),
        // The last line has no line end: it is put back as it was, and gets
        // one where a line follows.
        (14, "ddp", "one two\nthree\n|four"),
        (14, "ddkP", "one two\n|four\nthree\n"),
        // Nothing taken: what was deleted before stays.
        (0, "xA<esc>0d0p", "n|oe two\nthree\nfour"),
    ] {
        assert_eq!(run(t, at, typed), want, "{at} {typed}");
    }
    // One undo step for the delete, one for the paste.
    let mut ed = editor(t);
    keys(&mut ed, "ddpu");
    assert_eq!(text(&ed), "three\nfour");
    keys(&mut ed, "u");
    assert_eq!(text(&ed), t);
}

/// One register for every editor, and the bytes are the ones deleted: no
/// text, no other line end.
#[test]
fn deleted_bytes_go_to_any_editor_as_they_were() {
    let _on = On::new();
    // A bare LF in the head stays one.
    let raw = b"GET / HTTP/1.1\r\nA: \xff\nB: 2\r\nC: 3\r\n\r\nx\r\ny";
    let mut ed = editor(raw);
    keys(&mut ed, "jddp");
    assert_eq!(
        ed.message().as_bytes(),
        b"GET / HTTP/1.1\r\nB: 2\r\nA: \xff\nC: 3\r\n\r\nx\r\ny"
    );
    let mut other = editor("GET /b HTTP/1.1\r\nHost: b\r\n\r\n");
    keys(&mut other, "p");
    assert_eq!(
        other.message().as_bytes(),
        b"GET /b HTTP/1.1\r\nA: \xff\nHost: b\r\n\r\n"
    );
    // From a body into a head: the head's line end.
    let mut body = editor("GET / HTTP/1.1\r\nHost: a\r\n\r\nX: 1\nrest");
    body.set_cursor(27);
    keys(&mut body, "ddggp");
    assert_eq!(
        body.message().as_bytes(),
        b"GET / HTTP/1.1\r\nX: 1\r\nHost: a\r\n\r\nrest"
    );
    // Into an empty body: the line itself, no blank line before it.
    let mut one = editor("GET / HTTP/1.1\r\n\r\n{\"a\":1}");
    keys(&mut one, "Gdd");
    let mut empty = editor("GET / HTTP/1.1\r\n\r\n");
    keys(&mut empty, "Gp");
    assert_eq!(
        empty.message().as_bytes(),
        b"GET / HTTP/1.1\r\n\r\n{\"a\":1}"
    );
}

/// A refused delete keeps nothing.
#[test]
fn a_refused_delete_is_not_kept() {
    let _on = On::new();
    let mut ed = editor("ab");
    keys(&mut ed, "x");
    let mut hex = editor(b"GET / HTTP/1.1\r\n\r\n\x00\x01\x02\xff");
    assert!(matches!(keys(&mut hex, "Gx"), EditorOutcome::Rejected(_)));
    keys(&mut ed, "p");
    assert_eq!(text(&ed), "ba");
}

/// A composed change is one undo step, an insert session with everything
/// typed in it too; a move inside Insert starts the next one.
#[test]
fn one_change_is_one_undo_step() {
    let _on = On::new();
    for typed in [
        "3dd",
        "daw",
        "ciwtwo words here<esc>",
        "oX-A: b c<cr>X-C: d<esc>",
        "Oa b<bs><bs>c<esc>",
        "Afoo bar baz<c-w><c-w>x<esc>",
        "VjcX Y<esc>",
        "3J",
        "wgUw",
        "5rx",
    ] {
        let mut ed = editor(REQ);
        keys(&mut ed, typed);
        let after = text(&ed);
        assert_ne!(after, REQ, "{typed}");
        keys(&mut ed, "u");
        assert_eq!(text(&ed), REQ, "{typed}");
        assert_eq!(sub(&ed), VimSub::Normal, "{typed}");
        keys(&mut ed, "<c-r>");
        assert_eq!(text(&ed), after, "{typed} again");
    }
    let mut ed = editor("abc");
    keys(&mut ed, "ix y");
    ed.handle(&Action::Key("right".parse().unwrap()));
    keys(&mut ed, "z<esc>");
    assert_eq!(text(&ed), "x yazbc");
    keys(&mut ed, "u");
    assert_eq!(text(&ed), "x yabc");
    keys(&mut ed, "xx2u");
    assert_eq!(text(&ed), "x yabc");
}

#[test]
fn repeat() {
    let _on = On::new();
    assert_eq!(run("abcdef", 0, "x.."), "|def");
    assert_eq!(run("a b c d", 0, "dw."), "|c d");
    assert_eq!(run("a b c d e", 0, "dw2."), "|d e");
    assert_eq!(run("a\nb\nc", 0, "dd."), "|c");
    assert_eq!(run("abc", 0, "rXl."), "X|Xc");
    // One verb only: a change that went on in Insert is not repeated, and
    // neither is the one before it.
    let mut ed = editor("abc def");
    keys(&mut ed, "xciwZ<esc>");
    assert_eq!(
        keys(&mut ed, "."),
        EditorOutcome::Rejected(Rejection::NoRepeat)
    );
    assert_eq!(text(&ed), "Z def");
    assert_eq!(
        keys(&mut ed, ":"),
        EditorOutcome::Rejected(Rejection::NoCommandLine)
    );
}

#[test]
fn url_encoding_operators() {
    let _on = On::new();
    assert_eq!(run("a%20b%2Fc d", 0, "guW"), "|a b/c d");
    assert_eq!(run("a&b c", 0, "vllgU"), "|a%26b c");
}

/// The find bar and the clipboard are the app's: a key only asks.
#[test]
fn asks() {
    let _on = On::new();
    let mut ed = editor(REQ);
    for (k, want) in [
        ("/", FindCmd::Open),
        ("?", FindCmd::Open),
        ("n", FindCmd::Next),
        ("N", FindCmd::Prev),
    ] {
        assert_eq!(keys(&mut ed, k), EditorOutcome::Handled);
        assert_eq!(ed.take_ask(), Some(Ask::Find(want)), "{k}");
    }
    assert_eq!(ed.take_ask(), None);
}

/// Every key is taken, HEXE's chords included, and changes nothing vim does
/// not mean by it.
#[test]
fn no_key_is_left_to_the_host() {
    let _on = On::new();
    let mut ed = editor(REQ);
    for c in [
        "ctrl+space",
        "ctrl+k",
        "ctrl+z",
        "ctrl+x",
        "ctrl+v",
        "alt+k",
        "alt+left",
        "f5",
        "ctrl+i",
        "ctrl+q",
        "z",
        "q",
        "@",
        "&",
    ] {
        for typed in ["", "i"] {
            keys(&mut ed, typed);
            let before = text(&ed);
            let chord: KeyChord = c.parse().unwrap();
            let out = ed.handle(&Action::Key(chord));
            if typed.is_empty() || chord.text().is_none() {
                assert_eq!(out, EditorOutcome::Handled, "{typed} {c}");
                assert_eq!(text(&ed), before, "{typed} {c}");
            }
            keys(&mut ed, "<esc>");
        }
    }
}

#[test]
fn head_line_ends_are_the_messages_own() {
    let _on = On::new();
    let mut ed = editor(REQ);
    keys(&mut ed, "oX-A: 1<esc>");
    assert!(text(&ed).starts_with("POST /a/b?id=1&q=x%20y HTTP/1.1\r\nX-A: 1\r\nHost:"));
    keys(&mut ed, "jddJ");
    let t = text(&ed);
    assert!(
        t.contains("X-A: 1\r\nCookie: sid=abc; t=\"q r\"\r\n{"),
        "{t:?}"
    );
}

/// A buffer that is no UTF-8: bytes in, the same bytes out (rule 2).
#[test]
fn byte_exact_on_non_utf8() {
    let _on = On::new();
    let raw = b"\xff\xfe one\n\x00two \xc3\xa9x\nend".to_vec();
    let opts = EditorOptions {
        mode: ViewMode::Text,
        ..EditorOptions::default()
    };
    let mut ed = editor(&raw).with_options(opts);
    keys(&mut ed, "x");
    assert_eq!(ed.message().as_bytes(), &raw[1..]);
    keys(&mut ed, "u");
    assert_eq!(ed.message().as_bytes(), raw);
    keys(&mut ed, "yy");
    assert_eq!(ed.take_ask(), Some(Ask::Copy(b"\xff\xfe one\n".to_vec())));
    keys(&mut ed, "jdd");
    assert_eq!(ed.message().as_bytes(), b"\xff\xfe one\nend");
    keys(&mut ed, "u0Wx");
    assert_eq!(ed.message().as_bytes(), b"\xff\xfe one\n\x00two x\nend");
}

#[test]
fn read_only_and_opted_out_editors_are_never_modal() {
    let _on = On::new();
    for opts in [
        EditorOptions {
            read_only: true,
            ..EditorOptions::default()
        },
        EditorOptions {
            modal: false,
            ..EditorOptions::default()
        },
        EditorOptions {
            mode: ViewMode::Hex,
            ..EditorOptions::default()
        },
    ] {
        let ed = editor(REQ).with_options(opts);
        assert_eq!(
            (ed.vim_sub(), ed.mode_chip(), ed.block_at()),
            (None, None, None)
        );
    }
}

/// The hex view refuses edits in vim mode as typing there does, and no
/// refused change leaves the editor in Insert.
#[test]
fn the_hex_body_refuses() {
    let _on = On::new();
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: image/png\r\n\r\n".to_vec();
    raw.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
    let mut ed = editor(&raw);
    keys(&mut ed, "G");
    for typed in ["x", "cw", "dd", "i", "o", "rX", "D"] {
        assert_eq!(
            keys(&mut ed, typed),
            EditorOutcome::Rejected(Rejection::BinaryBody),
            "{typed}"
        );
        assert_eq!(sub(&ed), VimSub::Normal, "{typed}");
        assert_eq!(ed.message().as_bytes(), raw, "{typed}");
    }
    keys(&mut ed, "ggdd");
    assert!(ed.message().as_bytes().starts_with(b"Content-Type"));
}

/// The line edits are actions of their own: the same bytes in HEXE mode.
#[test]
fn line_actions_in_hexe_mode() {
    seed(false);
    let act = |at: usize, a: Action| {
        let mut ed = editor("one two\nthree");
        ed.set_cursor(at);
        assert_eq!(ed.handle(&a), EditorOutcome::Edited);
        let mut t = text(&ed);
        t.insert(ed.cursor(), '|');
        ed.handle(&Action::Undo);
        assert_eq!(text(&ed), "one two\nthree", "{a:?}");
        t
    };
    assert_eq!(act(3, Action::DeleteToEol), "one|\nthree");
    assert_eq!(
        act(3, Action::OpenLine { above: false }),
        "one two\n|\nthree"
    );
    assert_eq!(
        act(3, Action::OpenLine { above: true }),
        "|\none two\nthree"
    );
    assert_eq!(act(3, Action::JoinLine), "one two| three");
}

fn cells(ed: &Editor, w: u16, h: u16) -> (Buffer, super::super::EditorView) {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let view = ed.render(area, &mut buf, &Theme::default(), true);
    (buf, view)
}

fn inverted(buf: &Buffer) -> String {
    buf.content()
        .iter()
        .filter(|c| c.modifier.contains(Modifier::REVERSED))
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

/// The block caret covers the glyph it stands on, an escape whole; Insert
/// has the terminal's own caret.
#[test]
fn the_block_caret() {
    let _on = On::new();
    let mut ed = editor(b"a\x01b\tc\n\nd");
    let _ = cells(&ed, 40, 6);
    for (typed, want) in [("", "a"), ("l", "\\x01"), ("ll", "»"), ("j", " ")] {
        keys(&mut ed, typed);
        let (buf, view) = cells(&ed, 40, 6);
        assert_eq!(inverted(&buf), want, "{typed}");
        assert!(view.cursor.is_some() && view.terminal_caret().is_none());
    }
    keys(&mut ed, "i");
    let (buf, view) = cells(&ed, 40, 6);
    assert_eq!(inverted(&buf), "");
    assert!(view.terminal_caret().is_some());
}

/// The status row at the spec's widths.
#[test]
fn the_mode_chip() {
    let _on = On::new();
    let mut ed = editor(REQ);
    let mut out = String::new();
    for typed in ["", "2d", "<esc>i", "<esc>v", "V"] {
        keys(&mut ed, typed);
        for w in [100, 60, 30, 18, 8] {
            let line = ed.status().line(w, &Theme::default());
            out.push_str(&format!("{w:>3} {line}\n"));
        }
    }
    set(false);
    out.push_str(&format!(
        "100 {}\n",
        ed.status().line(100, &Theme::default())
    ));
    insta::assert_snapshot!(out);
}

proptest::proptest! {
    /// Any keys over any bytes: no panic, the caret and the selection stay
    /// in the message, and undoing everything brings back the first bytes.
    #[test]
    fn any_keys_over_any_bytes(
        raw in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..60),
        text_mode in proptest::prelude::any::<bool>(),
        typed in proptest::collection::vec(
            proptest::sample::select(vec![
                "h", "j", "k", "l", "w", "b", "e", "W", "B", "E", "0", "$", "^", "gg", "G",
                "{", "}", "x", "X", "dd", "d", "c", "y", "D", "C", "S", "J", "o", "O", "i",
                "a", "A", "I", "v", "V", "p", "P", "r", "u", "<c-r>", ".", "3", "2", "iw",
                "a\"", "i(", "f", "t", ";", ",", "gu", "gU", "<esc>", "<cr>", "<bs>", "é",
                " ", "<c-d>", "<c-u>", "<c-f>", "<c-w>",
            ]),
            0..40,
        ),
    ) {
        let _on = On::new();
        let mode = if text_mode { ViewMode::Text } else { ViewMode::Http };
        let mut ed = editor(&raw).with_options(EditorOptions { mode, ..EditorOptions::default() });
        for k in typed {
            keys(&mut ed, k);
            if ed.take_ask() == Some(Ask::Paste) {
                ed.handle(&Action::Paste("p\u{e9}\r\nq\n".into()));
            }
            let len = ed.message().len();
            proptest::prop_assert!(ed.cursor() <= len);
            proptest::prop_assert!(ed.block_at().is_none_or(|b| b <= len));
            let _ = cells(&ed, 24, 5);
        }
        keys(&mut ed, "<esc><esc>");
        for _ in 0..200 {
            ed.handle(&Action::Undo);
        }
        proptest::prop_assert_eq!(ed.message().as_bytes(), &raw[..]);
    }
}
