//! Vim mode of the message editor (`docs/ux/editor-vim.md`): the shared
//! switch, an editor's place in vim's grammar, and the parser that turns
//! keys into one [`Cmd`]. [`run`] carries a command out with the editor's
//! own motions and edits, so undo, byte exactness and the read-only refusals
//! are the ones every other edit has.
//!
//! The mode belongs to the editor role, not to a host: every editable
//! message editor is modal while the switch is on
//! ([`EditorOptions::modal`](super::EditorOptions::modal) opts out).

use std::cell::{Cell, RefCell};

use super::handle::is_word;
use crate::action::FindCmd;
use crate::keymap::chord::Key;
use crate::keymap::KeyChord;

mod run;
#[cfg(test)]
mod tests;

/// The shared mode switch.
#[derive(Debug, Clone, Copy, Default)]
struct Switch {
    on: bool,
    /// Changes with every flip: an editor with another epoch starts over in
    /// Normal.
    epoch: u64,
    /// The mode is worth naming: it is vim, or was in this session.
    named: bool,
}

thread_local! {
    // One switch for every editor (decision E). The editors live on the UI
    // thread only, and each test has a thread, so a switch, of its own.
    static SWITCH: Cell<Switch> = const {
        Cell::new(Switch { on: false, epoch: 0, named: false })
    };
    // Vim's unnamed register, for deletes only: one for every editor too.
    static DELETED: RefCell<Option<Deleted>> = const { RefCell::new(None) };
}

/// What the last `d`, `c` or `x` took, for `p`: the bytes as they were, not
/// text. It never leaves HEXE.
#[derive(Debug, Clone)]
struct Deleted {
    bytes: Vec<u8>,
    /// Whole lines: put as lines of their own.
    lines: bool,
    /// Taken from the head, whose line ends are the protocol's.
    head: bool,
    /// It held a recorded `{{name}}`: put back, it is still not the user's.
    recorded: bool,
}

/// HEXE put something on the clipboard: that is the newer text now, so `p`
/// pastes it and not what was deleted before.
pub fn forget_deleted() {
    DELETED.take();
}

/// True while the editable message editors are in vim mode.
pub fn on() -> bool {
    SWITCH.get().on
}

/// Throws the switch (or leaves it where it is).
pub fn set(on: bool) {
    let was = SWITCH.get();
    if was.on != on {
        SWITCH.set(Switch {
            on,
            epoch: was.epoch.wrapping_add(1),
            named: true,
        });
    }
}

/// The switch of a new session, as the config says.
pub fn seed(on: bool) {
    forget_deleted();
    let epoch = SWITCH.get().epoch.wrapping_add(1);
    SWITCH.set(Switch {
        on,
        epoch,
        named: on,
    });
}

/// Largest count: more is a slip, and a paste or a motion that often would
/// only stall the UI.
const MAX_COUNT: usize = 9999;

/// Where an editor in vim mode is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimSub {
    /// Keys are commands.
    Normal,
    /// Keys type.
    Insert,
    /// Motions grow the selection.
    Visual {
        /// By whole lines.
        line: bool,
    },
}

impl VimSub {
    /// The mode's words, as the chip and the tree show them.
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "VIM · NORMAL",
            Self::Insert => "VIM · INSERT",
            Self::Visual { line: false } => "VIM · VISUAL",
            Self::Visual { line: true } => "VIM · VISUAL LINE",
        }
    }
}

/// What an editor asks of the app, which owns the clipboard and the find
/// bar and tells the host ([`Editor::take_ask`](super::Editor::take_ask)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Put these bytes on the clipboard (`y`).
    Copy(Vec<u8>),
    /// Paste the clipboard back into this editor (`p`, when nothing was
    /// deleted since the last copy).
    Paste,
    /// Open or step the find bar (`/`, `n`).
    Find(FindCmd),
    /// Run `Action::Undo` (or, false, `Redo`) so many times: the host has
    /// its own part in both (Ritual's positions, Recast's template note).
    History {
        /// Undo, not redo.
        undo: bool,
        /// How often.
        times: usize,
    },
}

/// The mode chip of the status row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeChip {
    /// `HEXE`, or the sub-mode with what is pending: `VIM · NORMAL 3d`.
    pub text: String,
    /// Vim's Normal: keys are commands (drawn in the accent).
    pub armed: bool,
    /// Vim's: worth more than the position's counts. `HEXE` says what every
    /// field does and gives way first.
    pub modal: bool,
}

/// One editor's vim state. Visual is not here but for its lines: it is
/// "something is selected", so a selection made with the mouse is one too.
#[derive(Debug, Clone, Default)]
pub(super) struct VimState {
    epoch: u64,
    insert: bool,
    /// Line-wise Visual: the offsets it started at and stands on. Holds
    /// only while the selection is exactly those lines.
    lines: Option<(usize, usize)>,
    pending: Pending,
    /// The last `f` `F` `t` `T`, for `;` and `,`.
    seek: Option<Seek>,
    /// The last change, for `.`; `None` after one that went on in Insert.
    last: Option<Cmd>,
    /// A paste `p` asked for and has not got yet.
    put: Option<Put>,
}

/// Where a paste asked for by `p` goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Put {
    before: bool,
    count: usize,
}

/// An operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Delete,
    Change,
    Yank,
    /// `gu`: URL-decode.
    Decode,
    /// `gU`: URL-encode.
    Encode,
}

/// `f` `F` `t` `T`: to a character on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seek {
    ch: char,
    back: bool,
    /// Stop short of it.
    till: bool,
}

/// A caret motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    FirstNonBlank,
    LineEnd,
    /// `Enter`: the next line's first non-blank.
    NextLine,
    WordForward {
        big: bool,
    },
    WordBack {
        big: bool,
    },
    WordEnd {
        big: bool,
    },
    /// `gg`; with a count, that line.
    Top,
    /// `G`; with a count, that line.
    Bottom,
    BlockBack,
    BlockForward,
    Seek(Seek),
    /// `;`, and `,` the other way.
    SeekAgain {
        reverse: bool,
    },
    /// Whole pages, or half ones.
    Page {
        down: bool,
        half: bool,
    },
}

/// A text object (`iw`, `a"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Object {
    around: bool,
    what: Thing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thing {
    Word { big: bool },
    Quoted(u8),
    Between(u8, u8),
}

/// What an operator works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Motion(Motion),
    Object(Object),
    /// The caret's line, and `count - 1` below it.
    Lines,
    /// What Visual has selected; with `lines`, all of every line it touches.
    Selection {
        lines: bool,
    },
}

/// Where Insert starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Caret,
    After,
    FirstNonBlank,
    LineEnd,
}

/// One whole command. A count that was not typed is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmd {
    Move(Motion, Option<usize>),
    Op(Op, On, Option<usize>),
    Insert(At),
    Open { above: bool },
    Replace(char, usize),
    Join(usize),
    Put { before: bool, count: usize },
    Undo(usize),
    Redo(usize),
    Visual { line: bool },
    SwapEnds,
    Select(Object),
    Again(Option<usize>),
    Find(FindCmd),
    ScrollRows { down: bool, count: usize },
    CommandLine,
}

/// A key that waits for the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefix {
    G,
    Seek { back: bool, till: bool },
    Replace,
    Object { around: bool },
}

/// A command typed so far.
#[derive(Debug, Clone, Default)]
struct Pending {
    count: Option<usize>,
    /// The operator, and the count typed before it.
    op: Option<(Op, Option<usize>)>,
    prefix: Option<Prefix>,
    /// The keys, for the chip.
    typed: String,
}

/// What a key did to a [`Pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fed {
    /// More keys to come.
    More,
    /// The command is whole.
    Done(Cmd),
    /// No command: what was typed is dropped, as in vim.
    Nothing,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.count.is_none() && self.op.is_none() && self.prefix.is_none()
    }

    /// Takes one key. `visual`: something is selected, so an operator needs
    /// no motion.
    fn feed(&mut self, chord: &KeyChord, visual: bool) -> Fed {
        let fed = self.step(chord, visual);
        if fed == Fed::More {
            self.typed.extend(chord.text());
        } else {
            *self = Self::default();
        }
        fed
    }

    /// Both counts multiplied (`2d3w` is six words).
    fn total(&self) -> Option<usize> {
        let before = self.op.and_then(|(_, n)| n);
        match (before, self.count) {
            (Some(a), Some(b)) => Some((a * b).min(MAX_COUNT)),
            (a, b) => a.or(b),
        }
    }

    fn step(&mut self, chord: &KeyChord, visual: bool) -> Fed {
        let n = self.total();
        let times = n.unwrap_or(1);
        if let Some(prefix) = self.prefix {
            let ch = match chord.key {
                Key::Enter if prefix == Prefix::Replace => Some('\n'),
                Key::Tab => Some('\t'),
                _ => chord.text(),
            };
            return ch.map_or(Fed::Nothing, |c| self.after(prefix, c, visual));
        }
        if chord.text().is_none() && (chord.mods.ctrl || chord.mods.alt || chord.mods.super_) {
            return self.control(chord, n);
        }
        let motion = match chord.key {
            Key::Left | Key::Backspace => Some(Motion::Left),
            Key::Right => Some(Motion::Right),
            Key::Up => Some(Motion::Up),
            Key::Down => Some(Motion::Down),
            Key::Home => Some(Motion::LineStart),
            Key::End => Some(Motion::LineEnd),
            Key::Enter => Some(Motion::NextLine),
            Key::PageUp | Key::PageDown => Some(Motion::Page {
                down: chord.key == Key::PageDown,
                half: false,
            }),
            _ => None,
        };
        if let Some(m) = motion {
            return self.motion(m);
        }
        let c = match chord.key {
            Key::Delete => 'x',
            Key::Insert => 'i',
            _ => match chord.text() {
                Some(c) => c,
                None => return Fed::Nothing,
            },
        };
        if let Some(d) = c.to_digit(10).filter(|d| *d > 0 || self.count.is_some()) {
            // A digit always fits a usize.
            let d = usize::try_from(d).unwrap_or(0);
            self.count = Some((self.count.unwrap_or(0) * 10 + d).min(MAX_COUNT));
            return Fed::More;
        }
        let motion = match c {
            'h' => Motion::Left,
            'l' | ' ' => Motion::Right,
            'k' => Motion::Up,
            'j' => Motion::Down,
            '0' => Motion::LineStart,
            '^' | '_' => Motion::FirstNonBlank,
            '$' => Motion::LineEnd,
            '+' => Motion::NextLine,
            'w' | 'W' => Motion::WordForward { big: c == 'W' },
            'b' | 'B' => Motion::WordBack { big: c == 'B' },
            'e' | 'E' => Motion::WordEnd { big: c == 'E' },
            'G' => Motion::Bottom,
            '{' => Motion::BlockBack,
            '}' => Motion::BlockForward,
            ';' => Motion::SeekAgain { reverse: false },
            ',' => Motion::SeekAgain { reverse: true },
            'g' => return self.wait(Prefix::G),
            'f' | 'F' | 't' | 'T' => {
                return self.wait(Prefix::Seek {
                    back: c.is_uppercase(),
                    till: c.eq_ignore_ascii_case(&'t'),
                })
            }
            'i' | 'a' if visual || self.op.is_some() => {
                return self.wait(Prefix::Object { around: c == 'a' })
            }
            'd' => return self.operator(Op::Delete, visual),
            'c' => return self.operator(Op::Change, visual),
            'y' => return self.operator(Op::Yank, visual),
            // Everything below is a command of its own: no operator's end.
            _ if self.op.is_some() => return Fed::Nothing,
            _ => return self.command(c, visual, n, times),
        };
        self.motion(motion)
    }

    fn wait(&mut self, prefix: Prefix) -> Fed {
        self.prefix = Some(prefix);
        Fed::More
    }

    fn motion(&self, m: Motion) -> Fed {
        let n = self.total();
        Fed::Done(match self.op {
            Some((op, _)) => Cmd::Op(op, On::Motion(m), n),
            None => Cmd::Move(m, n),
        })
    }

    /// An operator key: on the selection at once, doubled on whole lines,
    /// else it waits for its motion.
    fn operator(&mut self, op: Op, visual: bool) -> Fed {
        if visual {
            return Fed::Done(Cmd::Op(op, On::Selection { lines: false }, None));
        }
        match self.op {
            Some((before, _)) if before == op => Fed::Done(Cmd::Op(op, On::Lines, self.total())),
            Some(_) => Fed::Nothing,
            None => {
                self.op = Some((op, self.count.take()));
                self.prefix = None;
                Fed::More
            }
        }
    }

    /// The commands that are neither motion nor operator.
    fn command(&mut self, c: char, visual: bool, n: Option<usize>, times: usize) -> Fed {
        let selected = |op, lines| Cmd::Op(op, On::Selection { lines }, None);
        let to = |op, m| Cmd::Op(op, On::Motion(m), n);
        Fed::Done(match c {
            'x' | 's' | 'r' | 'X' | 'D' | 'S' | 'R' | 'C' | 'Y' if visual => match c {
                'x' => selected(Op::Delete, false),
                's' => selected(Op::Change, false),
                'X' | 'D' => selected(Op::Delete, true),
                'Y' => selected(Op::Yank, true),
                'r' => return self.wait(Prefix::Replace),
                _ => selected(Op::Change, true),
            },
            'x' => to(Op::Delete, Motion::Right),
            'X' => to(Op::Delete, Motion::Left),
            's' => to(Op::Change, Motion::Right),
            'D' => to(Op::Delete, Motion::LineEnd),
            'C' => to(Op::Change, Motion::LineEnd),
            'S' => Cmd::Op(Op::Change, On::Lines, n),
            'Y' => Cmd::Op(Op::Yank, On::Lines, n),
            'r' => return self.wait(Prefix::Replace),
            'i' => Cmd::Insert(At::Caret),
            'a' => Cmd::Insert(At::After),
            'I' => Cmd::Insert(At::FirstNonBlank),
            'A' => Cmd::Insert(At::LineEnd),
            'o' if visual => Cmd::SwapEnds,
            'o' | 'O' => Cmd::Open { above: c == 'O' },
            'J' => Cmd::Join(times),
            'p' | 'P' => Cmd::Put {
                before: c == 'P',
                count: times,
            },
            'u' if !visual => Cmd::Undo(times),
            'v' | 'V' => Cmd::Visual { line: c == 'V' },
            '.' if !visual => Cmd::Again(n),
            // HEXE has one find bar, which searches the whole message.
            '/' | '?' => Cmd::Find(FindCmd::Open),
            'n' => Cmd::Find(FindCmd::Next),
            'N' => Cmd::Find(FindCmd::Prev),
            ':' => Cmd::CommandLine,
            _ => return Fed::Nothing,
        })
    }

    /// The key after a prefix.
    fn after(&mut self, prefix: Prefix, c: char, visual: bool) -> Fed {
        match prefix {
            Prefix::Seek { back, till } => self.motion(Motion::Seek(Seek { ch: c, back, till })),
            Prefix::Replace => Fed::Done(Cmd::Replace(c, self.total().unwrap_or(1))),
            Prefix::G => match c {
                'g' => self.motion(Motion::Top),
                'u' | 'U' => {
                    let op = if c == 'u' { Op::Decode } else { Op::Encode };
                    self.operator(op, visual)
                }
                _ => Fed::Nothing,
            },
            Prefix::Object { around } => {
                let what = match c {
                    'w' | 'W' => Thing::Word { big: c == 'W' },
                    '"' => Thing::Quoted(b'"'),
                    '\'' => Thing::Quoted(b'\''),
                    '`' => Thing::Quoted(b'`'),
                    '(' | ')' | 'b' => Thing::Between(b'(', b')'),
                    '[' | ']' => Thing::Between(b'[', b']'),
                    '{' | '}' | 'B' => Thing::Between(b'{', b'}'),
                    '<' | '>' => Thing::Between(b'<', b'>'),
                    _ => return Fed::Nothing,
                };
                let object = Object { around, what };
                Fed::Done(match self.op {
                    Some((op, _)) => Cmd::Op(op, On::Object(object), None),
                    None => Cmd::Select(object),
                })
            }
        }
    }

    /// Vim's own Ctrl chords.
    fn control(&self, chord: &KeyChord, n: Option<usize>) -> Fed {
        let m = chord.mods;
        let plain = m.ctrl && !m.alt && !m.shift && !m.super_;
        let Key::Char(c) = chord.key else {
            return Fed::Nothing;
        };
        if !plain || self.op.is_some() {
            return Fed::Nothing;
        }
        let count = n.unwrap_or(1);
        Fed::Done(match c {
            'f' | 'b' | 'd' | 'u' => Cmd::Move(
                Motion::Page {
                    down: matches!(c, 'f' | 'd'),
                    half: matches!(c, 'd' | 'u'),
                },
                n,
            ),
            'r' => Cmd::Redo(count),
            'e' | 'y' => Cmd::ScrollRows {
                down: c == 'e',
                count,
            },
            _ => return Fed::Nothing,
        })
    }
}

/// What a byte is to the word motions: 0 blank, 1 word, 2 punctuation. With
/// `big` (`W`), everything but blanks is one word.
fn class(b: u8, big: bool) -> u8 {
    match b {
        b' ' | b'\t' | b'\r' | b'\n' => 0,
        _ if big || is_word(b) => 1,
        _ => 2,
    }
}
