//! Terminal input decoding we own, instead of crossterm's reader (QA-5,
//! QA-360).
//!
//! The steady-state input reader ([`super::reader`]) reads raw bytes from the
//! tty itself and turns them into [`Event`]s here, rather than calling
//! `crossterm::event::read`. This fixes two faults in crossterm 0.29's own
//! reader that leaked "ghost input" into focused fields:
//!
//! * **QA-360** — crossterm's `use-dev-tty` source assumes a non-blocking
//!   file descriptor, but `tty_fd()` hands it blocking stdin. On a partial
//!   escape sequence it loops on `read(2)` with its reader lock held and
//!   blocks until the rest arrives; when the reader is stopped to launch the
//!   external editor, the thread is stuck there, steals the editor's first
//!   keys, and the next reader blocks the UI thread. We never loop a read:
//!   [`super::reader`] polls, reads once, and keeps any partial sequence in
//!   [`Decoder`]'s buffer for the next read, so stopping is always prompt.
//! * **QA-5** — crossterm's incremental parser clears its *whole* buffer when
//!   a UTF-8 sequence is invalid, so a stray lead byte (`\xc3`) swallows the
//!   next key, `Ctrl+Q` included. [`Decoder`] drops only the offending lead
//!   byte and re-parses the rest, so the following key survives.
//!
//! The decoder is a faithful port of crossterm 0.29's `parse_event`
//! (`event/sys/unix/parse.rs`): legacy keys, `CSI`/`SS3` function keys with
//! modifiers, the kitty keyboard protocol (`CSI … u`, event types, alternate
//! keys, functional codepoints), bracketed paste, focus events and SGR/normal
//! mouse reports are all decoded exactly as crossterm would, so the chords the
//! keymap sees are unchanged. crossterm's parser tests are ported verbatim
//! below as a parity oracle. Terminal *replies* (cursor position, primary
//! device attributes, kitty keyboard flags) are recognised and **dropped**
//! rather than surfaced, so a late probe reply never becomes a keystroke.

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MediaKeyCode,
    ModifierKeyCode, MouseButton, MouseEvent, MouseEventKind,
};

/// What [`parse_event`] made of the bytes at the front of the buffer.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// A decoded input event.
    Event(Event),
    /// Several input events from one sequence: the characters of a kitty
    /// key report's associated text (compose, an IME commit).
    Events(Vec<Event>),
    /// A recognised terminal reply (cursor position, DA1) that is consumed but
    /// never delivered as input.
    Dropped,
    /// The kitty keyboard flags reply (`CSI ? flags u`): also consumed, but it
    /// means the terminal supports the protocol, so a late one (after the
    /// probe) still turns enhancement on (QA-941).
    KittyKeyboardReply,
    /// A cell or window size report (`CSI 6 ; h ; w t`, `CSI 4 ; h ; w t`):
    /// consumed, never a key, and kept for the Render view, which asks for
    /// them again after a resize (renderer audit D2).
    Size(SizeReport),
    /// The buffer holds the start of a sequence; more bytes are needed.
    NeedMore,
}

/// A terminal's answer to a size query, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeReport {
    /// One cell (`CSI 16 t` → `CSI 6 ; height ; width t`).
    Cell {
        /// Cell width.
        width: u16,
        /// Cell height.
        height: u16,
    },
    /// The text area (`CSI 14 t` → `CSI 4 ; height ; width t`).
    Window {
        /// Text area width.
        width: u16,
        /// Text area height.
        height: u16,
    },
}

/// Largest cell side believed from a report, pixels (the startup probe's
/// bound).
const MAX_REPORTED_CELL: u16 = 512;

/// Size reports kept until the reader takes them (a hostile stream cannot
/// grow the list).
const MAX_SIZE_REPORTS: usize = 8;

/// A byte run that is not a valid sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParseErr {
    /// The failure was an invalid UTF-8 lead/continuation: dropping the one
    /// leading byte lets the rest (e.g. the next key) parse (QA-5). Other
    /// malformed sequences clear the whole buffer to resync, as crossterm
    /// does.
    recover_one: bool,
}

fn parse_err() -> ParseErr {
    ParseErr { recover_one: false }
}

fn utf8_err() -> ParseErr {
    ParseErr { recover_one: true }
}

/// Longest incomplete non-paste sequence kept before giving up and
/// resyncing. The longest real sequence (a kitty `CSI u` with alternate and
/// text codepoints) is well under this; a bracketed paste is exempt because
/// its body may be arbitrarily large.
const MAX_SEQUENCE: usize = 1024;

/// Hard cap on an *in-progress* bracketed paste before it is abandoned. A real
/// paste can be large, so the body has no tight limit, but an unterminated one
/// (a hostile `ESC[200~` with no closing `ESC[201~`) must not grow the buffer
/// forever and abort the process on allocation, so it is resynced past this.
const PASTE_MAX: usize = 16 * 1024 * 1024;

/// Start of a bracketed paste, whose body is not length-bounded.
const PASTE_START: &[u8] = b"\x1b[200~";

/// Incremental decoder: raw tty bytes in, [`Event`]s out, mirroring
/// crossterm's `Parser` byte-at-a-time accumulation.
#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    /// Set when a kitty keyboard flags reply was decoded (QA-941); taken by
    /// the reader to push the enhancement flags if it arrived late.
    kitty_keyboard_seen: bool,
    /// Size reports decoded since the reader last took them (at most
    /// [`MAX_SIZE_REPORTS`], the newest kept).
    size_reports: Vec<SizeReport>,
}

impl Decoder {
    /// Whether a kitty keyboard flags reply was seen since the last call
    /// (QA-941). A late one means the terminal supports the protocol after the
    /// probe gave up, so the reader turns enhancement on.
    pub fn take_kitty_keyboard_seen(&mut self) -> bool {
        std::mem::take(&mut self.kitty_keyboard_seen)
    }

    /// The size reports seen since the last call, oldest first.
    pub fn take_size_reports(&mut self) -> Vec<SizeReport> {
        std::mem::take(&mut self.size_reports)
    }

    /// Feeds one read's bytes and returns every complete event in them.
    /// `chunk_full` is true when the read filled its buffer, so more bytes
    /// may be waiting (it controls whether a trailing lone `Esc` is emitted
    /// now or held for the next read, exactly as crossterm's source decides).
    pub fn feed(&mut self, chunk: &[u8], chunk_full: bool) -> Vec<Event> {
        let mut out = Vec::new();
        let len = chunk.len();
        for (idx, &byte) in chunk.iter().enumerate() {
            let more = idx + 1 < len || chunk_full;
            self.buffer.push(byte);
            loop {
                match parse_event(&self.buffer, more) {
                    Ok(Outcome::Event(event)) => {
                        out.push(event);
                        self.buffer.clear();
                        break;
                    }
                    Ok(Outcome::Events(events)) => {
                        out.extend(events);
                        self.buffer.clear();
                        break;
                    }
                    Ok(Outcome::Dropped) => {
                        self.buffer.clear();
                        break;
                    }
                    Ok(Outcome::KittyKeyboardReply) => {
                        self.kitty_keyboard_seen = true;
                        self.buffer.clear();
                        break;
                    }
                    Ok(Outcome::Size(report)) => {
                        if self.size_reports.len() >= MAX_SIZE_REPORTS {
                            self.size_reports.remove(0);
                        }
                        self.size_reports.push(report);
                        self.buffer.clear();
                        break;
                    }
                    Ok(Outcome::NeedMore) => {
                        // A sequence that never completes must not grow the
                        // buffer without bound. A non-paste sequence is capped
                        // tight (MAX_SEQUENCE); a bracketed paste has no tight
                        // limit of its own, but an unterminated one would
                        // otherwise grow forever and abort on allocation, so it
                        // is resynced past a loose cap (PASTE_MAX).
                        let cap = if self.buffer.starts_with(PASTE_START) {
                            PASTE_MAX
                        } else {
                            MAX_SEQUENCE
                        };
                        if self.buffer.len() > cap {
                            self.buffer.clear();
                        }
                        break;
                    }
                    // QA-5: a bad UTF-8 lead eats only itself; re-parse the
                    // rest (the next key is still in the buffer).
                    Err(e) if e.recover_one && self.buffer.len() > 1 => {
                        self.buffer.remove(0);
                    }
                    Err(_) => {
                        self.buffer.clear();
                        break;
                    }
                }
            }
        }
        out
    }
}

/// Decodes the escape/byte sequence at the front of `buffer`. `input_available`
/// is whether more bytes are known to follow (a lone `Esc` with more coming
/// may yet start a sequence). Port of crossterm 0.29 `parse_event`.
fn parse_event(buffer: &[u8], input_available: bool) -> Result<Outcome, ParseErr> {
    if buffer.is_empty() {
        return Ok(Outcome::NeedMore);
    }
    match buffer[0] {
        b'\x1B' => {
            if buffer.len() == 1 {
                if input_available {
                    // Possible Esc sequence.
                    Ok(Outcome::NeedMore)
                } else {
                    Ok(key(KeyCode::Esc))
                }
            } else {
                match buffer[1] {
                    b'O' => {
                        if buffer.len() == 2 {
                            Ok(Outcome::NeedMore)
                        } else {
                            match buffer[2] {
                                b'D' => Ok(key(KeyCode::Left)),
                                b'C' => Ok(key(KeyCode::Right)),
                                b'A' => Ok(key(KeyCode::Up)),
                                b'B' => Ok(key(KeyCode::Down)),
                                b'H' => Ok(key(KeyCode::Home)),
                                b'F' => Ok(key(KeyCode::End)),
                                // F1-F4
                                val @ b'P'..=b'S' => Ok(key(KeyCode::F(1 + val - b'P'))),
                                _ => Err(parse_err()),
                            }
                        }
                    }
                    b'[' => parse_csi(buffer),
                    b'\x1B' => Ok(key(KeyCode::Esc)),
                    _ => parse_event(&buffer[1..], input_available).map(|outcome| {
                        if let Outcome::Event(Event::Key(key_event)) = outcome {
                            let mut alt = key_event;
                            alt.modifiers |= KeyModifiers::ALT;
                            Outcome::Event(Event::Key(alt))
                        } else {
                            outcome
                        }
                    }),
                }
            }
        }
        b'\r' => Ok(key(KeyCode::Enter)),
        // Issue #371 (crossterm): in raw mode `\n` means Ctrl+J, not Enter.
        b'\n' if !is_raw_mode_enabled() => Ok(key(KeyCode::Enter)),
        b'\t' => Ok(key(KeyCode::Tab)),
        b'\x7F' => Ok(key(KeyCode::Backspace)),
        c @ b'\x01'..=b'\x1A' => Ok(key_mods(
            KeyCode::Char((c - 0x1 + b'a') as char),
            KeyModifiers::CONTROL,
        )),
        c @ b'\x1C'..=b'\x1F' => Ok(key_mods(
            KeyCode::Char((c - 0x1C + b'4') as char),
            KeyModifiers::CONTROL,
        )),
        b'\0' => Ok(key_mods(KeyCode::Char(' '), KeyModifiers::CONTROL)),
        _ => parse_utf8_char(buffer).map(|maybe_char| match maybe_char {
            Some(c) => Outcome::Event(Event::Key(char_code_to_event(KeyCode::Char(c)))),
            None => Outcome::NeedMore,
        }),
    }
}

/// True when raw mode is on (the reader only runs then; a query failure is
/// treated as raw so `\n` stays Ctrl+J, matching the running app).
fn is_raw_mode_enabled() -> bool {
    crossterm::terminal::is_raw_mode_enabled().unwrap_or(true)
}

fn key(code: KeyCode) -> Outcome {
    Outcome::Event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

fn key_mods(code: KeyCode, modifiers: KeyModifiers) -> Outcome {
    Outcome::Event(Event::Key(KeyEvent::new(code, modifiers)))
}

/// Adds the shift modifier for an uppercase char, as crossterm does.
fn char_code_to_event(code: KeyCode) -> KeyEvent {
    let modifiers = match code {
        KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
        _ => KeyModifiers::empty(),
    };
    KeyEvent::new(code, modifiers)
}

fn next_parsed<T: std::str::FromStr>(iter: &mut dyn Iterator<Item = &str>) -> Result<T, ParseErr> {
    iter.next()
        .ok_or_else(parse_err)?
        .parse::<T>()
        .map_err(|_| parse_err())
}

/// The modifier mask and event kind of a kitty `mods[:kind]` field. The
/// mask is `1 + bits`; with Caps Lock (64) and Num Lock (128) set as well
/// as every modifier it reaches 256, so it is read as a `u16` (crossterm's
/// `u8` refuses such a key outright).
fn modifier_and_kind_parsed(iter: &mut dyn Iterator<Item = &str>) -> Result<(u16, u8), ParseErr> {
    let mut sub_split = iter.next().ok_or_else(parse_err)?.split(':');
    let modifier_mask = next_parsed::<u16>(&mut sub_split)?;
    if let Ok(kind_code) = next_parsed::<u8>(&mut sub_split) {
        Ok((modifier_mask, kind_code))
    } else {
        Ok((modifier_mask, 1))
    }
}

/// The modifiers of a kitty mask (`1 + bits`). The lock bits, Caps Lock
/// (64) and Num Lock (128), are not modifiers and are never part of a
/// chord: they are dropped here (see [`caps_lock`] for the one place
/// Caps Lock matters).
fn parse_modifiers(mask: u16) -> KeyModifiers {
    let modifier_mask = mask.saturating_sub(1);
    let mut modifiers = KeyModifiers::empty();
    if modifier_mask & 1 != 0 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if modifier_mask & 2 != 0 {
        modifiers |= KeyModifiers::ALT;
    }
    if modifier_mask & 4 != 0 {
        modifiers |= KeyModifiers::CONTROL;
    }
    if modifier_mask & 8 != 0 {
        modifiers |= KeyModifiers::SUPER;
    }
    if modifier_mask & 16 != 0 {
        modifiers |= KeyModifiers::HYPER;
    }
    if modifier_mask & 32 != 0 {
        modifiers |= KeyModifiers::META;
    }
    modifiers
}

fn parse_key_event_kind(kind: u8) -> KeyEventKind {
    match kind {
        1 => KeyEventKind::Press,
        2 => KeyEventKind::Repeat,
        3 => KeyEventKind::Release,
        _ => KeyEventKind::Press,
    }
}

fn parse_csi(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    debug_assert!(buffer.starts_with(b"\x1B[")); // ESC [
    if buffer.len() == 2 {
        return Ok(Outcome::NeedMore);
    }
    let outcome = match buffer[2] {
        b'[' => {
            if buffer.len() == 3 {
                Outcome::NeedMore
            } else {
                match buffer[3] {
                    val @ b'A'..=b'E' => Outcome::Event(Event::Key(KeyEvent::new(
                        KeyCode::F(1 + val - b'A'),
                        KeyModifiers::NONE,
                    ))),
                    _ => return Err(parse_err()),
                }
            }
        }
        b'D' => key_out(KeyCode::Left),
        b'C' => key_out(KeyCode::Right),
        b'A' => key_out(KeyCode::Up),
        b'B' => key_out(KeyCode::Down),
        b'H' => key_out(KeyCode::Home),
        b'F' => key_out(KeyCode::End),
        b'Z' => Outcome::Event(Event::Key(KeyEvent::new_with_kind(
            KeyCode::BackTab,
            KeyModifiers::SHIFT,
            KeyEventKind::Press,
        ))),
        b'M' => return parse_csi_normal_mouse(buffer),
        b'<' => return parse_csi_sgr_mouse(buffer),
        b'I' => Outcome::Event(Event::FocusGained),
        b'O' => Outcome::Event(Event::FocusLost),
        b';' => return parse_csi_modifier_key_code(buffer),
        // P, Q, S for kitty legacy functional keys (the leading 1 is omitted
        // when no modifiers are held).
        b'P' => key_out(KeyCode::F(1)),
        b'Q' => key_out(KeyCode::F(2)),
        b'S' => key_out(KeyCode::F(4)),
        b'?' => match buffer[buffer.len() - 1] {
            // Kitty keyboard flags and primary device attributes: terminal
            // replies we consume but never deliver as keys. A kitty reply also
            // means the protocol is supported (QA-941).
            b'u' => return Ok(Outcome::KittyKeyboardReply),
            b'c' => return Ok(Outcome::Dropped),
            _ => Outcome::NeedMore,
        },
        b'0'..=b'9' => {
            if buffer.len() == 3 {
                Outcome::NeedMore
            } else {
                let last_byte = buffer[buffer.len() - 1];
                if !(64..=126).contains(&last_byte) {
                    Outcome::NeedMore
                } else if buffer.starts_with(b"\x1B[200~") {
                    return parse_csi_bracketed_paste(buffer);
                } else {
                    match last_byte {
                        b'M' => return parse_csi_rxvt_mouse(buffer),
                        b'~' => return parse_csi_special_key_code(buffer),
                        b'u' => return parse_csi_u_encoded_key_code(buffer),
                        // Cursor position report: a terminal reply, dropped.
                        b'R' => return Ok(Outcome::Dropped),
                        // Window manipulation reports: the size ones are
                        // kept, the rest dropped; never keys.
                        b't' => return Ok(size_report(buffer)),
                        _ => return parse_csi_modifier_key_code(buffer),
                    }
                }
            }
        }
        _ => return Err(parse_err()),
    };
    Ok(outcome)
}

/// `CSI 6 ; h ; w t` (cell) or `CSI 4 ; h ; w t` (text area) as a size
/// report; any other or malformed `CSI … t` is dropped.
fn size_report(buffer: &[u8]) -> Outcome {
    let params = buffer
        .get(2..buffer.len().saturating_sub(1))
        .and_then(|p| std::str::from_utf8(p).ok())
        .unwrap_or_default();
    let mut nums = params.split(';').map(|n| n.parse::<u16>().ok());
    let (Some(Some(kind)), Some(Some(height)), Some(Some(width)), None) =
        (nums.next(), nums.next(), nums.next(), nums.next())
    else {
        return Outcome::Dropped;
    };
    if width == 0 || height == 0 {
        return Outcome::Dropped;
    }
    match kind {
        6 if width <= MAX_REPORTED_CELL && height <= MAX_REPORTED_CELL => {
            Outcome::Size(SizeReport::Cell { width, height })
        }
        4 => Outcome::Size(SizeReport::Window { width, height }),
        _ => Outcome::Dropped,
    }
}

fn key_out(code: KeyCode) -> Outcome {
    Outcome::Event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

fn parse_csi_modifier_key_code(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    let s = std::str::from_utf8(&buffer[2..buffer.len() - 1]).map_err(|_| parse_err())?;
    let mut split = s.split(';');
    split.next();

    let (modifiers, kind) =
        if let Ok((modifier_mask, kind_code)) = modifier_and_kind_parsed(&mut split) {
            (
                parse_modifiers(modifier_mask),
                parse_key_event_kind(kind_code),
            )
        } else if buffer.len() > 3 {
            (
                parse_modifiers(
                    (buffer[buffer.len() - 2] as char)
                        .to_digit(10)
                        .ok_or_else(parse_err)? as u16,
                ),
                KeyEventKind::Press,
            )
        } else {
            (KeyModifiers::NONE, KeyEventKind::Press)
        };
    let key = buffer[buffer.len() - 1];
    let keycode = match key {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'F' => KeyCode::End,
        b'H' => KeyCode::Home,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'R' => KeyCode::F(3),
        b'S' => KeyCode::F(4),
        _ => return Err(parse_err()),
    };
    Ok(Outcome::Event(Event::Key(KeyEvent::new_with_kind(
        keycode, modifiers, kind,
    ))))
}

/// Kitty functional key codepoints → key code (crossterm's table; the keypad
/// and modifier state it also returns is unused by the keymap, so dropped).
fn translate_functional_key_code(codepoint: u32) -> Option<KeyCode> {
    let keypad = match codepoint {
        57399 => Some(KeyCode::Char('0')),
        57400 => Some(KeyCode::Char('1')),
        57401 => Some(KeyCode::Char('2')),
        57402 => Some(KeyCode::Char('3')),
        57403 => Some(KeyCode::Char('4')),
        57404 => Some(KeyCode::Char('5')),
        57405 => Some(KeyCode::Char('6')),
        57406 => Some(KeyCode::Char('7')),
        57407 => Some(KeyCode::Char('8')),
        57408 => Some(KeyCode::Char('9')),
        57409 => Some(KeyCode::Char('.')),
        57410 => Some(KeyCode::Char('/')),
        57411 => Some(KeyCode::Char('*')),
        57412 => Some(KeyCode::Char('-')),
        57413 => Some(KeyCode::Char('+')),
        57414 => Some(KeyCode::Enter),
        57415 => Some(KeyCode::Char('=')),
        57416 => Some(KeyCode::Char(',')),
        57417 => Some(KeyCode::Left),
        57418 => Some(KeyCode::Right),
        57419 => Some(KeyCode::Up),
        57420 => Some(KeyCode::Down),
        57421 => Some(KeyCode::PageUp),
        57422 => Some(KeyCode::PageDown),
        57423 => Some(KeyCode::Home),
        57424 => Some(KeyCode::End),
        57425 => Some(KeyCode::Insert),
        57426 => Some(KeyCode::Delete),
        57427 => Some(KeyCode::KeypadBegin),
        _ => None,
    };
    if keypad.is_some() {
        return keypad;
    }
    match codepoint {
        57358 => Some(KeyCode::CapsLock),
        57359 => Some(KeyCode::ScrollLock),
        57360 => Some(KeyCode::NumLock),
        57361 => Some(KeyCode::PrintScreen),
        57362 => Some(KeyCode::Pause),
        57363 => Some(KeyCode::Menu),
        57376 => Some(KeyCode::F(13)),
        57377 => Some(KeyCode::F(14)),
        57378 => Some(KeyCode::F(15)),
        57379 => Some(KeyCode::F(16)),
        57380 => Some(KeyCode::F(17)),
        57381 => Some(KeyCode::F(18)),
        57382 => Some(KeyCode::F(19)),
        57383 => Some(KeyCode::F(20)),
        57384 => Some(KeyCode::F(21)),
        57385 => Some(KeyCode::F(22)),
        57386 => Some(KeyCode::F(23)),
        57387 => Some(KeyCode::F(24)),
        57388 => Some(KeyCode::F(25)),
        57389 => Some(KeyCode::F(26)),
        57390 => Some(KeyCode::F(27)),
        57391 => Some(KeyCode::F(28)),
        57392 => Some(KeyCode::F(29)),
        57393 => Some(KeyCode::F(30)),
        57394 => Some(KeyCode::F(31)),
        57395 => Some(KeyCode::F(32)),
        57396 => Some(KeyCode::F(33)),
        57397 => Some(KeyCode::F(34)),
        57398 => Some(KeyCode::F(35)),
        57428 => Some(KeyCode::Media(MediaKeyCode::Play)),
        57429 => Some(KeyCode::Media(MediaKeyCode::Pause)),
        57430 => Some(KeyCode::Media(MediaKeyCode::PlayPause)),
        57431 => Some(KeyCode::Media(MediaKeyCode::Reverse)),
        57432 => Some(KeyCode::Media(MediaKeyCode::Stop)),
        57433 => Some(KeyCode::Media(MediaKeyCode::FastForward)),
        57434 => Some(KeyCode::Media(MediaKeyCode::Rewind)),
        57435 => Some(KeyCode::Media(MediaKeyCode::TrackNext)),
        57436 => Some(KeyCode::Media(MediaKeyCode::TrackPrevious)),
        57437 => Some(KeyCode::Media(MediaKeyCode::Record)),
        57438 => Some(KeyCode::Media(MediaKeyCode::LowerVolume)),
        57439 => Some(KeyCode::Media(MediaKeyCode::RaiseVolume)),
        57440 => Some(KeyCode::Media(MediaKeyCode::MuteVolume)),
        57441 => Some(KeyCode::Modifier(ModifierKeyCode::LeftShift)),
        57442 => Some(KeyCode::Modifier(ModifierKeyCode::LeftControl)),
        57443 => Some(KeyCode::Modifier(ModifierKeyCode::LeftAlt)),
        57444 => Some(KeyCode::Modifier(ModifierKeyCode::LeftSuper)),
        57445 => Some(KeyCode::Modifier(ModifierKeyCode::LeftHyper)),
        57446 => Some(KeyCode::Modifier(ModifierKeyCode::LeftMeta)),
        57447 => Some(KeyCode::Modifier(ModifierKeyCode::RightShift)),
        57448 => Some(KeyCode::Modifier(ModifierKeyCode::RightControl)),
        57449 => Some(KeyCode::Modifier(ModifierKeyCode::RightAlt)),
        57450 => Some(KeyCode::Modifier(ModifierKeyCode::RightSuper)),
        57451 => Some(KeyCode::Modifier(ModifierKeyCode::RightHyper)),
        57452 => Some(KeyCode::Modifier(ModifierKeyCode::RightMeta)),
        57453 => Some(KeyCode::Modifier(ModifierKeyCode::IsoLevel3Shift)),
        57454 => Some(KeyCode::Modifier(ModifierKeyCode::IsoLevel5Shift)),
        _ => None,
    }
}

fn parse_csi_u_encoded_key_code(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    debug_assert!(buffer.starts_with(b"\x1B[") && buffer.ends_with(b"u"));
    let s = std::str::from_utf8(&buffer[2..buffer.len() - 1]).map_err(|_| parse_err())?;
    let mut split = s.split(';');

    let mut codepoints = split.next().ok_or_else(parse_err)?.split(':');
    let codepoint = codepoints
        .next()
        .ok_or_else(parse_err)?
        .parse::<u32>()
        .map_err(|_| parse_err())?;

    let (mut modifiers, kind, mask) =
        if let Ok((modifier_mask, kind_code)) = modifier_and_kind_parsed(&mut split) {
            (
                parse_modifiers(modifier_mask),
                parse_key_event_kind(kind_code),
                modifier_mask,
            )
        } else {
            (KeyModifiers::NONE, KeyEventKind::Press, 1)
        };

    // Associated text (flag 16, `terminal::KEYBOARD_FLAGS`): what the key
    // typed. Typing uses it instead of the key code, which is the unshifted
    // key and so wrong under Caps Lock, AltGr or compose; the events are
    // then exactly what the same text sent as plain bytes decodes to.
    if let Some(text) = associated_text(split.next(), modifiers, kind) {
        return Ok(text);
    }
    // Code 0 is "no key" (kitty sends it with text that has no key, e.g.
    // an IME commit); without usable text there is nothing to deliver, so
    // it is consumed rather than becoming a NUL character key.
    if codepoint == 0 {
        return Ok(Outcome::Dropped);
    }

    // REPORT_ALTERNATE_KEYS: `code:shifted:base`. Both are optional (an
    // empty field is absent).
    let alternate = |field: Option<&str>| {
        field
            .and_then(|cp| cp.parse::<u32>().ok())
            .and_then(char::from_u32)
    };
    let shifted_key = alternate(codepoints.next());
    let base_key = alternate(codepoints.next());

    let mut keycode = if let Some(special) = translate_functional_key_code(codepoint) {
        special
    } else if let Some(c) = char::from_u32(codepoint) {
        match c {
            '\x1B' => KeyCode::Esc,
            '\r' => KeyCode::Enter,
            '\n' if !is_raw_mode_enabled() => KeyCode::Enter,
            '\t' => {
                if modifiers.contains(KeyModifiers::SHIFT) {
                    KeyCode::BackTab
                } else {
                    KeyCode::Tab
                }
            }
            '\x7F' => KeyCode::Backspace,
            _ => KeyCode::Char(c),
        }
    } else {
        return Err(parse_err());
    };

    if let KeyCode::Modifier(modifier_keycode) = keycode {
        match modifier_keycode {
            ModifierKeyCode::LeftAlt | ModifierKeyCode::RightAlt => {
                modifiers.set(KeyModifiers::ALT, true);
            }
            ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl => {
                modifiers.set(KeyModifiers::CONTROL, true);
            }
            ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift => {
                modifiers.set(KeyModifiers::SHIFT, true);
            }
            ModifierKeyCode::LeftSuper | ModifierKeyCode::RightSuper => {
                modifiers.set(KeyModifiers::SUPER, true);
            }
            ModifierKeyCode::LeftHyper | ModifierKeyCode::RightHyper => {
                modifiers.set(KeyModifiers::HYPER, true);
            }
            ModifierKeyCode::LeftMeta | ModifierKeyCode::RightMeta => {
                modifiers.set(KeyModifiers::META, true);
            }
            _ => {}
        }
    }

    // A Ctrl chord on a non-Latin layout (Cyrillic, Greek, …): the key
    // code is the layout's letter (`ф`), which no binding names. Legacy
    // terminals send the control byte of the key's Latin letter (`ctrl+a`
    // for the key under `ф`), so the base layout key is used instead, and
    // Shift stays a modifier (`ctrl+shift+a`). Only when the code is not
    // ASCII and the base key is an ASCII letter: `ctrl+ö` (base `;`) and
    // AZERTY's `ctrl+a` (base `q`) keep what the layout typed.
    let base_letter = base_key.filter(char::is_ascii_lowercase);
    if let (KeyCode::Char(c), Some(base)) = (keycode, base_letter) {
        if modifiers.contains(KeyModifiers::CONTROL) && !c.is_ascii() {
            return Ok(Outcome::Event(Event::Key(
                KeyEvent::new_with_kind_and_state(
                    KeyCode::Char(base),
                    modifiers,
                    kind,
                    KeyEventState::empty(),
                ),
            )));
        }
    }

    // REPORT_ALTERNATE_KEYS: a shifted event carries the shifted character as
    // a second ':'-separated codepoint; use it and drop the shift modifier.
    if modifiers.contains(KeyModifiers::SHIFT) {
        if let Some(shifted) = shifted_key {
            keycode = KeyCode::Char(shifted);
            modifiers.set(KeyModifiers::SHIFT, false);
        }
    }

    // A terminal with all keys as escape codes but without associated text
    // reports Caps Lock only as a lock bit on the lowercase key: type the
    // capital it would have typed.
    if let KeyCode::Char(c) = keycode {
        if caps_lock(mask) && !modifiers.intersects(TEXT_BLOCKING) {
            if let Some(upper) = single_upper(c) {
                return Ok(Outcome::Event(Event::Key(
                    KeyEvent::new_with_kind_and_state(
                        KeyCode::Char(upper),
                        modifiers | KeyModifiers::SHIFT,
                        kind,
                        KeyEventState::empty(),
                    ),
                )));
            }
        }
    }

    Ok(Outcome::Event(Event::Key(
        KeyEvent::new_with_kind_and_state(keycode, modifiers, kind, KeyEventState::empty()),
    )))
}

/// Modifiers under which a key is a chord, not typing: its associated text
/// (if a terminal sends one) is ignored then, as legacy terminals send no
/// text for them either.
const TEXT_BLOCKING: KeyModifiers = KeyModifiers::CONTROL
    .union(KeyModifiers::ALT)
    .union(KeyModifiers::SUPER)
    .union(KeyModifiers::HYPER)
    .union(KeyModifiers::META);

/// Whether a kitty mask (`1 + bits`) has the Caps Lock bit (64).
fn caps_lock(mask: u16) -> bool {
    mask.saturating_sub(1) & 64 != 0
}

/// The one-character uppercase of `c`, if it has one and differs.
fn single_upper(c: char) -> Option<char> {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) if u != c => Some(u),
        _ => None,
    }
}

/// Most characters one key event's associated text is decoded into; a
/// longer field is cut (the sequence itself is already capped by
/// [`MAX_SEQUENCE`]).
const MAX_TEXT_CHARS: usize = 32;

/// The typing events for a kitty `CSI u` text field (`cp:cp:…`): one
/// character key per codepoint, each as plain UTF-8 input would decode
/// ([`char_code_to_event`]: an uppercase letter carries Shift), with the
/// report's kind. `None` (use the key code) when there is no field, the
/// event is a release, a chord modifier is held, or no codepoint is a
/// printable character.
fn associated_text(
    field: Option<&str>,
    modifiers: KeyModifiers,
    kind: KeyEventKind,
) -> Option<Outcome> {
    let field = field.filter(|f| !f.is_empty())?;
    if kind == KeyEventKind::Release || modifiers.intersects(TEXT_BLOCKING) {
        return None;
    }
    let events: Vec<Event> = field
        .split(':')
        .filter_map(|cp| cp.parse::<u32>().ok())
        .filter_map(char::from_u32)
        .filter(|c| !c.is_control())
        .take(MAX_TEXT_CHARS)
        .map(|c| {
            let mut ev = char_code_to_event(KeyCode::Char(c));
            ev.kind = kind;
            Event::Key(ev)
        })
        .collect();
    match events.len() {
        0 => None,
        1 => events.into_iter().next().map(Outcome::Event),
        _ => Some(Outcome::Events(events)),
    }
}

fn parse_csi_special_key_code(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    debug_assert!(buffer.starts_with(b"\x1B[") && buffer.ends_with(b"~"));
    let s = std::str::from_utf8(&buffer[2..buffer.len() - 1]).map_err(|_| parse_err())?;
    let mut split = s.split(';');
    let first = next_parsed::<u8>(&mut split)?;

    let (modifiers, kind) =
        if let Ok((modifier_mask, kind_code)) = modifier_and_kind_parsed(&mut split) {
            (
                parse_modifiers(modifier_mask),
                parse_key_event_kind(kind_code),
            )
        } else {
            (KeyModifiers::NONE, KeyEventKind::Press)
        };

    let keycode = match first {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        v @ 11..=15 => KeyCode::F(v - 10),
        v @ 17..=21 => KeyCode::F(v - 11),
        v @ 23..=26 => KeyCode::F(v - 12),
        v @ 28..=29 => KeyCode::F(v - 15),
        v @ 31..=34 => KeyCode::F(v - 17),
        _ => return Err(parse_err()),
    };
    Ok(Outcome::Event(Event::Key(KeyEvent::new_with_kind(
        keycode, modifiers, kind,
    ))))
}

fn parse_csi_rxvt_mouse(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    // ESC [ Cb ; Cx ; Cy ; M
    debug_assert!(buffer.starts_with(b"\x1B[") && buffer.ends_with(b"M"));
    let s = std::str::from_utf8(&buffer[2..buffer.len() - 1]).map_err(|_| parse_err())?;
    let mut split = s.split(';');
    let cb = next_parsed::<u8>(&mut split)?
        .checked_sub(32)
        .ok_or_else(parse_err)?;
    let (kind, modifiers) = parse_cb(cb)?;
    let cx = next_parsed::<u16>(&mut split)?.saturating_sub(1);
    let cy = next_parsed::<u16>(&mut split)?.saturating_sub(1);
    Ok(Outcome::Event(Event::Mouse(MouseEvent {
        kind,
        column: cx,
        row: cy,
        modifiers,
    })))
}

fn parse_csi_normal_mouse(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    // ESC [ M CB Cx Cy (6 bytes).
    debug_assert!(buffer.starts_with(b"\x1B[M"));
    if buffer.len() < 6 {
        return Ok(Outcome::NeedMore);
    }
    let cb = buffer[3].checked_sub(32).ok_or_else(parse_err)?;
    let (kind, modifiers) = parse_cb(cb)?;
    let cx = u16::from(buffer[4].saturating_sub(32)).saturating_sub(1);
    let cy = u16::from(buffer[5].saturating_sub(32)).saturating_sub(1);
    Ok(Outcome::Event(Event::Mouse(MouseEvent {
        kind,
        column: cx,
        row: cy,
        modifiers,
    })))
}

fn parse_csi_sgr_mouse(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    // ESC [ < Cb ; Cx ; Cy (;) (M or m)
    debug_assert!(buffer.starts_with(b"\x1B[<"));
    if !buffer.ends_with(b"m") && !buffer.ends_with(b"M") {
        return Ok(Outcome::NeedMore);
    }
    let s = std::str::from_utf8(&buffer[3..buffer.len() - 1]).map_err(|_| parse_err())?;
    let mut split = s.split(';');
    let cb = next_parsed::<u8>(&mut split)?;
    let (kind, modifiers) = parse_cb(cb)?;
    let cx = next_parsed::<u16>(&mut split)?.saturating_sub(1);
    let cy = next_parsed::<u16>(&mut split)?.saturating_sub(1);
    // A trailing lowercase `m` is a release; uppercase `M` a press.
    let kind = if buffer.last() == Some(&b'm') {
        match kind {
            MouseEventKind::Down(button) => MouseEventKind::Up(button),
            other => other,
        }
    } else {
        kind
    };
    Ok(Outcome::Event(Event::Mouse(MouseEvent {
        kind,
        column: cx,
        row: cy,
        modifiers,
    })))
}

/// Decodes the Cb byte of a mouse report into a kind and its modifiers.
fn parse_cb(cb: u8) -> Result<(MouseEventKind, KeyModifiers), ParseErr> {
    let button_number = (cb & 0b0000_0011) | ((cb & 0b1100_0000) >> 4);
    let dragging = cb & 0b0010_0000 == 0b0010_0000;
    let kind = match (button_number, dragging) {
        (0, false) => MouseEventKind::Down(MouseButton::Left),
        (1, false) => MouseEventKind::Down(MouseButton::Middle),
        (2, false) => MouseEventKind::Down(MouseButton::Right),
        (0, true) => MouseEventKind::Drag(MouseButton::Left),
        (1, true) => MouseEventKind::Drag(MouseButton::Middle),
        (2, true) => MouseEventKind::Drag(MouseButton::Right),
        (3, false) => MouseEventKind::Up(MouseButton::Left),
        (3, true) | (4, true) | (5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return Err(parse_err()),
    };
    let mut modifiers = KeyModifiers::empty();
    if cb & 0b0000_0100 == 0b0000_0100 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if cb & 0b0000_1000 == 0b0000_1000 {
        modifiers |= KeyModifiers::ALT;
    }
    if cb & 0b0001_0000 == 0b0001_0000 {
        modifiers |= KeyModifiers::CONTROL;
    }
    Ok((kind, modifiers))
}

fn parse_csi_bracketed_paste(buffer: &[u8]) -> Result<Outcome, ParseErr> {
    // ESC [ 200 ~ pasted text ESC [ 201 ~
    debug_assert!(buffer.starts_with(b"\x1B[200~"));
    if !buffer.ends_with(b"\x1b[201~") {
        Ok(Outcome::NeedMore)
    } else {
        let raw = &buffer[6..buffer.len() - 6];
        let paste = String::from_utf8_lossy(raw);
        // QA-64: a paste with invalid UTF-8 cannot survive as an `Event::Paste`
        // `String`, so keep its raw bytes for the byte-exact editor to recover
        // (keyed by this exact lossy string). Valid UTF-8 pastes store nothing.
        if let std::borrow::Cow::Owned(_) = paste {
            super::raw_paste::remember(&paste, raw.to_vec());
        }
        Ok(Outcome::Event(Event::Paste(paste.into_owned())))
    }
}

/// Decodes the UTF-8 character at the front of `buffer`. `Ok(None)` means more
/// continuation bytes are needed; an invalid lead/continuation is a
/// recoverable error ([`utf8_err`]) so the reader drops only that byte (QA-5).
fn parse_utf8_char(buffer: &[u8]) -> Result<Option<char>, ParseErr> {
    match std::str::from_utf8(buffer) {
        Ok(s) => Ok(Some(s.chars().next().ok_or_else(parse_err)?)),
        Err(_) => {
            let required_bytes = match buffer[0] {
                (0x00..=0x7F) => 1,
                (0xC0..=0xDF) => 2,
                (0xE0..=0xEF) => 3,
                (0xF0..=0xF7) => 4,
                (0x80..=0xBF) | (0xF8..=0xFF) => return Err(utf8_err()),
            };
            if required_bytes > 1 && buffer.len() > 1 {
                for byte in &buffer[1..] {
                    if byte & !0b0011_1111 != 0b1000_0000 {
                        return Err(utf8_err());
                    }
                }
            }
            if buffer.len() < required_bytes {
                Ok(None)
            } else {
                Err(utf8_err())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes `bytes` as one read, as the reader would.
    fn events(bytes: &[u8]) -> Vec<Event> {
        Decoder::default().feed(bytes, false)
    }

    fn key_event(outcome: Result<Outcome, ParseErr>) -> Event {
        match outcome {
            Ok(Outcome::Event(e)) => e,
            other => panic!("expected an event, got {other:?}"),
        }
    }

    #[test]
    fn esc_key_only_when_nothing_follows() {
        assert_eq!(parse_event(b"\x1B", true), Ok(Outcome::NeedMore));
        assert_eq!(parse_event(b"\x1B", false), key(KeyCode::Esc).into_result());
    }

    #[test]
    fn alt_and_control_keys() {
        assert_eq!(
            key_event(parse_event(b"\x1Bc", false)),
            Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::ALT))
        );
        assert_eq!(
            key_event(parse_event(b"\x1BH", false)),
            Event::Key(KeyEvent::new(
                KeyCode::Char('H'),
                KeyModifiers::ALT | KeyModifiers::SHIFT
            ))
        );
        assert_eq!(
            key_event(parse_event(b"\x01", false)),
            Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            key_event(parse_event(b"\x00", false)),
            Event::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL))
        );
    }

    #[test]
    fn csi_arrows_function_keys_and_modifiers() {
        assert_eq!(
            key_event(parse_event(b"\x1B[D", false)),
            Event::Key(KeyCode::Left.into())
        );
        assert_eq!(
            key_event(parse_event(b"\x1B[1;5C", false)),
            Event::Key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL))
        );
        assert_eq!(
            key_event(parse_event(b"\x1B[3~", false)),
            Event::Key(KeyCode::Delete.into())
        );
        assert_eq!(
            key_event(parse_event(b"\x1B[5;2~", false)),
            Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::SHIFT))
        );
        assert_eq!(
            key_event(parse_event(b"\x1B[Z", false)),
            Event::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT))
        );
        assert_eq!(
            key_event(parse_event(b"\x1BOP", false)),
            Event::Key(KeyCode::F(1).into())
        );
        assert_eq!(
            key_event(parse_event(b"\x1B[24~", false)),
            Event::Key(KeyCode::F(12).into())
        );
    }

    #[test]
    fn focus_and_paste() {
        assert_eq!(key_event(parse_event(b"\x1B[I", false)), Event::FocusGained);
        assert_eq!(key_event(parse_event(b"\x1B[O", false)), Event::FocusLost);
        assert_eq!(
            events(b"\x1B[200~a\r\nb\x1B[201~"),
            vec![Event::Paste("a\r\nb".to_string())]
        );
    }

    #[test]
    fn kitty_u_encoded_keys() {
        // Ctrl+I is distinct from Tab in the kitty protocol.
        assert_eq!(
            key_event(parse_event(b"\x1B[105;5u", false)),
            Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Char('i'),
                KeyModifiers::CONTROL,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))
        );
        // Esc reported as CSI u.
        assert_eq!(
            key_event(parse_event(b"\x1B[27u", false)),
            Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Esc,
                KeyModifiers::NONE,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))
        );
        // Event type 3 is a release; the keymap ignores those.
        assert_eq!(
            key_event(parse_event(b"\x1B[97;1:3u", false)),
            Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Char('a'),
                KeyModifiers::NONE,
                KeyEventKind::Release,
                KeyEventState::empty(),
            ))
        );
        // Alternate (shifted) key: use the shifted codepoint, drop shift.
        assert_eq!(
            key_event(parse_event(b"\x1B[97:65;2u", false)),
            Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Char('A'),
                KeyModifiers::NONE,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))
        );
    }

    #[test]
    fn sgr_mouse_reports() {
        let down = key_event(parse_event(b"\x1B[<0;20;10M", false));
        assert_eq!(
            down,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 19,
                row: 9,
                modifiers: KeyModifiers::NONE,
            })
        );
        let up = key_event(parse_event(b"\x1B[<0;20;10m", false));
        assert!(matches!(
            up,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                ..
            })
        ));
    }

    #[test]
    fn terminal_replies_are_dropped_never_typed() {
        // DA1 and cursor position: consumed, no event.
        for reply in [&b"\x1B[?62;22c"[..], b"\x1B[20;30R"] {
            assert_eq!(parse_event(reply, false), Ok(Outcome::Dropped), "{reply:?}");
            assert!(events(reply).is_empty(), "{reply:?}");
        }
        // Kitty keyboard flags reply: consumed, no event, but flagged so a
        // late one can turn enhancement on (QA-941).
        for reply in [&b"\x1B[?1u"[..], b"\x1B[?0u"] {
            assert_eq!(
                parse_event(reply, false),
                Ok(Outcome::KittyKeyboardReply),
                "{reply:?}"
            );
            let mut dec = Decoder::default();
            assert!(dec.feed(reply, false).is_empty(), "{reply:?}");
            assert!(dec.take_kitty_keyboard_seen(), "{reply:?}");
            // Taking it clears it.
            assert!(!dec.take_kitty_keyboard_seen());
        }
        // A plain key does not set the flag.
        let mut dec = Decoder::default();
        let _ = dec.feed(b"a", false);
        assert!(!dec.take_kitty_keyboard_seen());
    }

    /// Audit D2: the answers to the size queries hexe sends again after a
    /// resize are kept for the Render view and never become keys; other
    /// and malformed `CSI … t` reports are dropped; the key after one
    /// still decodes.
    #[test]
    fn size_reports_are_kept_and_never_typed() {
        let mut dec = Decoder::default();
        let typed = dec.feed(b"\x1B[6;32;16t\x1B[4;600;800ta", false);
        assert_eq!(
            typed,
            vec![Event::Key(KeyEvent::new(
                KeyCode::Char('a'),
                KeyModifiers::NONE
            ))]
        );
        assert_eq!(
            dec.take_size_reports(),
            vec![
                SizeReport::Cell {
                    width: 16,
                    height: 32
                },
                SizeReport::Window {
                    width: 800,
                    height: 600
                },
            ]
        );
        assert!(dec.take_size_reports().is_empty(), "taking clears them");
        // Split across reads.
        assert!(dec.feed(b"\x1B[6;3", true).is_empty());
        assert!(dec.feed(b"2;16t", false).is_empty());
        assert_eq!(dec.take_size_reports().len(), 1);
        for bad in [
            &b"\x1B[6;0;16t"[..],
            b"\x1B[6;32;9999t",
            b"\x1B[8;24;80t",
            b"\x1B[6;32t",
            b"\x1B[6;32;16;1t",
            b"\x1B[6;;t",
            b"\x1B[4;99999;800t",
        ] {
            assert_eq!(parse_event(bad, false), Ok(Outcome::Dropped), "{bad:?}");
        }
        // A flood keeps only the newest few.
        for _ in 0..100 {
            let _ = dec.feed(b"\x1B[6;32;16t", false);
        }
        assert_eq!(dec.take_size_reports().len(), MAX_SIZE_REPORTS);
    }

    /// QA-5: a stray UTF-8 lead byte must not swallow the key after it. The
    /// `Ctrl+Q` right after `\xc3` still comes through.
    #[test]
    fn a_bad_utf8_lead_byte_drops_only_itself() {
        let out = events(b"\xc3\x11");
        assert_eq!(
            out,
            vec![Event::Key(KeyEvent::new(
                KeyCode::Char('q'),
                KeyModifiers::CONTROL
            ))]
        );
        // Split across reads, the same: `\xc3` is buffered, then dropped when
        // the next byte proves it is not a valid continuation.
        let mut dec = Decoder::default();
        assert!(dec.feed(b"\xc3", false).is_empty());
        assert_eq!(
            dec.feed(b"\x11", false),
            vec![Event::Key(KeyEvent::new(
                KeyCode::Char('q'),
                KeyModifiers::CONTROL
            ))]
        );
        // A longer bad run: each bad lead eats only itself, valid tail stays.
        assert_eq!(
            events(b"\xc3\xc3a"),
            vec![Event::Key(KeyEvent::new(
                KeyCode::Char('a'),
                KeyModifiers::NONE
            ))]
        );
        // A valid multibyte char still decodes whole.
        assert_eq!(
            events("é".as_bytes()),
            vec![Event::Key(KeyEvent::new(
                KeyCode::Char('é'),
                KeyModifiers::NONE
            ))]
        );
    }

    /// QA-360: a partial escape sequence is kept buffered, not forced to
    /// block a read; when the reader stops, nothing of the next input is
    /// consumed because each `feed` only decodes what it was given.
    #[test]
    fn a_partial_sequence_waits_for_its_rest() {
        let mut dec = Decoder::default();
        assert!(dec.feed(b"\x1B[", false).is_empty());
        assert!(dec.feed(b"1;5", false).is_empty());
        assert_eq!(
            dec.feed(b"C", false),
            vec![Event::Key(KeyEvent::new(
                KeyCode::Right,
                KeyModifiers::CONTROL
            ))]
        );
    }

    /// A lone trailing `Esc` is emitted once the read ends (nothing more
    /// pending), exactly as crossterm's source decides.
    #[test]
    fn a_lone_trailing_esc_is_the_esc_key() {
        assert_eq!(events(b"\x1B"), vec![Event::Key(KeyCode::Esc.into())]);
        // With more pending in the same read it starts a sequence instead.
        let mut dec = Decoder::default();
        assert!(dec.feed(b"\x1B", true).is_empty());
        assert_eq!(dec.feed(b"[A", false), vec![Event::Key(KeyCode::Up.into())]);
    }

    #[test]
    fn malformed_sequences_never_panic_and_resync() {
        // Garbage CSI, lone ST, huge params, truncated input: no panic, and
        // a following key still parses.
        for junk in [
            &b"\x1B[\x00"[..],
            b"\x1B[999999999999u",
            b"\x1B[<99;0;0M",
            b"\x1B[;;;;~",
            b"\xff\xfe",
        ] {
            let _ = events(junk);
        }
        // A resync: malformed CSI then a real key.
        let mut dec = Decoder::default();
        let out = dec.feed(b"\x1B[\x00a", false);
        assert!(
            out.iter()
                .any(|e| matches!(e, Event::Key(k) if k.code == KeyCode::Char('a'))),
            "{out:?}"
        );
    }

    #[test]
    fn decoding_arbitrary_byte_pairs_never_panics() {
        for prefix in [
            &b""[..],
            b"\x1B",
            b"\x1B[",
            b"\x1BO",
            b"\x1B[200~",
            b"\x1B[1;",
        ] {
            for a in 0..=255u8 {
                for b in [0u8, b'~', b'u', 0x1B, 0xff, b'1', b';', b'M', b'm'] {
                    let mut v = prefix.to_vec();
                    v.extend([a, b]);
                    let _ = events(&v);
                }
            }
        }
    }

    // Small helper so the `Esc` assertion above reads cleanly.
    impl Outcome {
        fn into_result(self) -> Result<Outcome, ParseErr> {
            Ok(self)
        }
    }

    // ----------------------------------------------------------------------
    // QA-decoder: adversarial fuzz + hardening for the hostile tty input path.
    // ----------------------------------------------------------------------

    use proptest::prelude::*;

    fn chr(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
    }

    /// Feeds `bytes` to one decoder cut into `pieces`, each non-final piece
    /// signalling `chunk_full = true` (more is pending), the last `false`. This
    /// is exactly the per-byte `more` sequence of one whole read, so the result
    /// must match [`events`] regardless of where the cuts fall — the cross-read
    /// buffering property the raw-tty reader relies on.
    fn events_cut(bytes: &[u8], mut cuts: Vec<usize>) -> Vec<Event> {
        cuts.retain(|&c| c > 0 && c < bytes.len());
        cuts.sort_unstable();
        cuts.dedup();
        let mut pieces: Vec<&[u8]> = Vec::new();
        let mut start = 0;
        for c in cuts {
            pieces.push(&bytes[start..c]);
            start = c;
        }
        pieces.push(&bytes[start..]);
        let n = pieces.len();
        let mut dec = Decoder::default();
        let mut out = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            out.extend(dec.feed(piece, i + 1 < n));
        }
        out
    }

    /// Crossterm-parity catalogue: every well-formed input the task lists
    /// decodes to the exact event crossterm would yield.
    #[test]
    fn parity_catalogue_of_well_formed_input() {
        let ctrl = |c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        let cases: &[(&[u8], Event)] = &[
            (b"a", chr('a')),
            (
                b"A",
                Event::Key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)),
            ),
            (b"\x01", ctrl('a')),
            (b"\r", Event::Key(KeyCode::Enter.into())),
            (b"\t", Event::Key(KeyCode::Tab.into())),
            (b"\x7F", Event::Key(KeyCode::Backspace.into())),
            // QA-CQ2-T2: legacy `Alt+;` (the Space menu in text entry).
            (
                b"\x1B;",
                Event::Key(KeyEvent::new(KeyCode::Char(';'), KeyModifiers::ALT)),
            ),
            (
                b"\x1Ba",
                Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT)),
            ),
            (b"\x1B[A", Event::Key(KeyCode::Up.into())),
            (b"\x1B[B", Event::Key(KeyCode::Down.into())),
            (b"\x1B[H", Event::Key(KeyCode::Home.into())),
            (b"\x1B[F", Event::Key(KeyCode::End.into())),
            (
                b"\x1B[1;5C",
                Event::Key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL)),
            ),
            (
                b"\x1B[1;2A",
                Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT)),
            ),
            (b"\x1BOP", Event::Key(KeyCode::F(1).into())),
            (b"\x1BOS", Event::Key(KeyCode::F(4).into())),
            (b"\x1BOH", Event::Key(KeyCode::Home.into())),
            (b"\x1B[P", Event::Key(KeyCode::F(1).into())),
            (b"\x1B[3~", Event::Key(KeyCode::Delete.into())),
            (b"\x1B[15~", Event::Key(KeyCode::F(5).into())),
            (b"\x1B[24~", Event::Key(KeyCode::F(12).into())),
            (
                b"\x1B[5;2~",
                Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::SHIFT)),
            ),
            (
                b"\x1B[Z",
                Event::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)),
            ),
            (b"\x1B[I", Event::FocusGained),
            (b"\x1B[O", Event::FocusLost),
            // kitty CSI-u: ctrl, alt, and the shifted-alternate path.
            (
                b"\x1B[105;5u",
                Event::Key(KeyEvent::new_with_kind_and_state(
                    KeyCode::Char('i'),
                    KeyModifiers::CONTROL,
                    KeyEventKind::Press,
                    KeyEventState::empty(),
                )),
            ),
            (
                b"\x1B[97;3u",
                Event::Key(KeyEvent::new_with_kind_and_state(
                    KeyCode::Char('a'),
                    KeyModifiers::ALT,
                    KeyEventKind::Press,
                    KeyEventState::empty(),
                )),
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(events(bytes), vec![want.clone()], "{bytes:?}");
            // And identical when split at every interior byte boundary.
            let all_cuts: Vec<usize> = (1..bytes.len()).collect();
            assert_eq!(
                events_cut(bytes, all_cuts),
                vec![want.clone()],
                "split {bytes:?}"
            );
        }
    }

    /// Bug #1's dependency: the kitty shifted-punctuation report for
    /// `Ctrl+Shift+,` / `Ctrl+Shift+.` must decode to the chord the keymap
    /// folds to `ctrl+<` / `ctrl+>` — the shifted codepoint kept, shift dropped.
    #[test]
    fn shifted_punctuation_chord_becomes_ctrl_angle() {
        // `,`=44 shifts to `<`=60, `.`=46 to `>`=62; mask 6 = shift(1)+ctrl(4)+1.
        let lt = events(b"\x1B[44:60;6u");
        assert_eq!(
            lt,
            vec![Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Char('<'),
                KeyModifiers::CONTROL,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))]
        );
        let gt = events(b"\x1B[46:62;6u");
        assert_eq!(
            gt,
            vec![Event::Key(KeyEvent::new_with_kind_and_state(
                KeyCode::Char('>'),
                KeyModifiers::CONTROL,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))]
        );
    }

    /// `hexe launch` / `terminal::KEYBOARD_FLAGS` (31): with all keys as
    /// escape codes and associated text, kitty reports every key as
    /// `CSI u`. Each real kitty report decodes to exactly the events (and
    /// so the chords and the typed text) the legacy bytes for the same key
    /// give.
    #[test]
    fn report_all_keys_matches_the_legacy_encoding() {
        use crate::keymap::KeyChord;
        let cases: &[(&[u8], &[u8], &str)] = &[
            (b"\x1b[97;;97u", b"a", "plain letter"),
            (b"\x1b[97:65;2;65u", b"A", "shifted letter"),
            (b"\x1b[49:33;2;33u", b"!", "shifted digit (US)"),
            (b"\x1b[46:62;2;62u", b">", "shifted punctuation"),
            (b"\x1b[32;;32u", b" ", "space"),
            (b"\x1b[32;2;32u", b" ", "shift+space types a space"),
            (b"\x1b[113;;64u", b"@", "AltGr+q on a German layout"),
            (b"\x1b[97;65;65u", b"A", "Caps Lock"),
            (b"\x1b[97;65u", b"A", "Caps Lock, no associated text"),
            (b"\x1b[97;129;97u", b"a", "Num Lock is not a modifier"),
            (b"\x1b[97;5u", b"\x01", "ctrl+a"),
            (b"\x1b[97;133u", b"\x01", "ctrl+a with Num Lock"),
            (b"\x1b[97;69u", b"\x01", "ctrl+a with Caps Lock"),
            (b"\x1b[97;3u", b"\x1ba", "alt+a"),
            (b"\x1b[97;3;97u", b"\x1ba", "alt+a: text ignored"),
            (
                "\x1b[1092::97;;1092u".as_bytes(),
                "ф".as_bytes(),
                "Cyrillic",
            ),
            (
                "\x1b[1092:1060:97;2;1060u".as_bytes(),
                "Ф".as_bytes(),
                "Cyrillic shifted",
            ),
            (b"\x1b[0;;233u", "é".as_bytes(), "compose / IME commit"),
            (b"\x1b[57400;129;49u", b"1", "keypad 1, Num Lock on"),
            (b"\x1b[13u", b"\r", "Enter"),
            (b"\x1b[9u", b"\t", "Tab"),
            (b"\x1b[9;2u", b"\x1b[Z", "Shift+Tab"),
            (b"\x1b[127u", b"\x7f", "Backspace"),
            (b"\x1b[57414u", b"\r", "keypad Enter"),
        ];
        for (kitty, legacy, what) in cases {
            let got = events(kitty);
            let want = events(legacy);
            assert_eq!(got, want, "{what}: {kitty:?}");
            let chord = |e: &[Event]| match e {
                [Event::Key(k)] => KeyChord::from_key_event(k),
                _ => None,
            };
            assert_eq!(chord(&got), chord(&want), "{what}");
            // Split at every byte, the same.
            let cuts: Vec<usize> = (1..kitty.len()).collect();
            assert_eq!(events_cut(kitty, cuts), want, "{what} split");
        }
        // Esc reported as CSI u is the Esc key.
        assert_eq!(events(b"\x1b[27u"), vec![Event::Key(KeyCode::Esc.into())]);
        // Several characters of text are several keys, in order.
        assert_eq!(events(b"\x1b[0;;101:769u"), vec![chr('e'), chr('\u{301}')]);
        // Every lock and modifier bit at once (mask 256) still decodes.
        assert!(matches!(
            events(b"\x1b[97:65;256u").as_slice(),
            [Event::Key(KeyEvent {
                code: KeyCode::Char('A'),
                ..
            })]
        ));
    }

    /// QA (launch review): kitty flags 31 reports, decoded and turned into
    /// the keymap's canonical chord (letters lowercase + `shift`,
    /// punctuation as the produced character with shift dropped). Each is
    /// also decoded split at every byte boundary.
    #[test]
    fn flags_31_reports_give_the_canonical_chord() {
        use crate::keymap::KeyChord;
        let chord_of = |bytes: &[u8]| -> Option<(KeyChord, KeyEventKind)> {
            let got = events(bytes);
            let cuts: Vec<usize> = (1..bytes.len()).collect();
            assert_eq!(events_cut(bytes, cuts), got, "split: {bytes:?}");
            match got.as_slice() {
                [Event::Key(k)] => KeyChord::from_key_event(k).map(|c| (c, k.kind)),
                _ => None,
            }
        };
        let parse = |s: &str| match s.parse::<KeyChord>() {
            Ok(c) => c,
            Err(e) => panic!("{s}: {e}"),
        };
        let press = KeyEventKind::Press;
        let cases: &[(&[u8], &str, KeyEventKind, &str)] = &[
            // US punctuation with Ctrl+Shift: with and without the
            // alternate (shifted) key.
            (b"\x1b[46:62;6u", "ctrl+>", press, "ctrl+shift+. alt key"),
            (b"\x1b[46;6u", "ctrl+>", press, "ctrl+shift+. no alt key"),
            (b"\x1b[44:60;6u", "ctrl+<", press, "ctrl+shift+,"),
            (b"\x1b[49:33;6u", "ctrl+!", press, "ctrl+shift+1"),
            // German layout: the produced character, never the US one.
            (b"\x1b[55:47;6u", "ctrl+/", press, "de ctrl+shift+7"),
            (b"\x1b[46:58;6u", "ctrl+:", press, "de ctrl+shift+."),
            // Letters: lowercase + shift, with or without the alternate,
            // and the lock bits never part of the chord.
            (b"\x1b[97:65;6u", "ctrl+shift+a", press, "alt key"),
            (b"\x1b[97;6u", "ctrl+shift+a", press, "no alt key"),
            (b"\x1b[97:65;70u", "ctrl+shift+a", press, "Caps Lock"),
            // Jump mode's key and Go to Jobs stay two keys (JUMP).
            (b"\x1b[106:74;67u", "alt+j", press, "alt+j with Caps Lock"),
            (
                b"\x1b[106:74;68u",
                "alt+shift+j",
                press,
                "alt+shift+j with it",
            ),
            (b"\x1b[113;133u", "ctrl+q", press, "Num Lock"),
            (b"\x1b[113;197u", "ctrl+q", press, "Caps + Num Lock"),
            (b"\x1b[113;256u", "ctrl+alt+shift+super+q", press, "all"),
            (b"\x1b[97:65;4u", "alt+shift+a", press, "alt+shift"),
            // Non-Latin layouts: Ctrl uses the base (Latin) key, as the
            // legacy control byte does; Alt keeps the layout's letter.
            (b"\x1b[1092::97;5u", "ctrl+a", press, "ru ctrl+ф"),
            (b"\x1b[1081::113;5u", "ctrl+q", press, "ru ctrl+й quits"),
            (
                b"\x1b[1092:1060:97;6u",
                "ctrl+shift+a",
                press,
                "ru ctrl+shift+ф",
            ),
            ("\x1b[1092::97;3u".as_bytes(), "alt+ф", press, "ru alt+ф"),
            ("\x1b[246::59;5u".as_bytes(), "ctrl+ö", press, "de ctrl+ö"),
            (b"\x1b[97::113;5u", "ctrl+a", press, "AZERTY ctrl+a"),
            // Enter/Tab/Backspace/Esc as CSI u, and their Ctrl twins.
            (b"\x1b[9u", "tab", press, "tab"),
            (b"\x1b[105;5u", "ctrl+i", press, "ctrl+i is not tab"),
            (b"\x1b[13u", "enter", press, "enter"),
            (b"\x1b[109;5u", "ctrl+m", press, "ctrl+m is not enter"),
            (b"\x1b[27u", "esc", press, "esc"),
            (b"\x1b[27;129u", "esc", press, "esc with Num Lock"),
            (b"\x1b[91;5u", "ctrl+[", press, "ctrl+[ is not esc"),
            (b"\x1b[13;2u", "shift+enter", press, "shift+enter"),
            (b"\x1b[32;5u", "ctrl+space", press, "ctrl+space"),
            (b"\x1b[9;5u", "ctrl+tab", press, "ctrl+tab"),
            (b"\x1b[9;2u", "backtab", press, "shift+tab"),
            (b"\x1b[127;5u", "ctrl+backspace", press, "ctrl+backspace"),
            // Function keys, legacy forms with event-type suffixes.
            (b"\x1bOP", "f1", press, "SS3 F1"),
            (b"\x1b[P", "f1", press, "CSI P"),
            (b"\x1b[1;1:3P", "f1", KeyEventKind::Release, "F1 release"),
            (b"\x1b[1;5:2P", "ctrl+f1", KeyEventKind::Repeat, "F1 repeat"),
            (b"\x1b[13~", "f3", press, "F3"),
            (b"\x1b[15~", "f5", press, "F5"),
            (b"\x1b[15;1:2~", "f5", KeyEventKind::Repeat, "F5 repeat"),
            (b"\x1b[15;5:3~", "ctrl+f5", KeyEventKind::Release, "F5 rel"),
            (b"\x1b[24;2~", "shift+f12", press, "shift+F12"),
            (b"\x1b[57376u", "f13", press, "F13"),
            (b"\x1b[1;1:3A", "up", KeyEventKind::Release, "up release"),
            (b"\x1b[3;1:2~", "delete", KeyEventKind::Repeat, "del repeat"),
            // Keypad: a digit with Num Lock (text), Insert without, Ctrl.
            (b"\x1b[57399;129;48u", "0", press, "KP 0"),
            (b"\x1b[57399;133u", "ctrl+0", press, "ctrl+KP 0"),
            (b"\x1b[57425u", "insert", press, "KP Insert"),
            (b"\x1b[57414;2u", "shift+enter", press, "shift+KP Enter"),
        ];
        for (bytes, want, kind, what) in cases {
            assert_eq!(
                chord_of(bytes),
                Some((parse(want), *kind)),
                "{what}: {bytes:?}"
            );
        }
        // The two spellings of the punctuation chord are one chord.
        assert_eq!(parse("ctrl+shift+."), parse("ctrl+>"));
    }

    /// QA (launch review): typing with flags 31. Associated text is typed
    /// (shift, Caps Lock, AltGr, compose, IME), control characters in it
    /// (ESC, C0, C1, DEL) never are, a report with only unusable text and
    /// no key (code 0) is nothing, and an oversized text field is bounded.
    #[test]
    fn flags_31_text_is_typed_and_never_controls() {
        let typed = |bytes: &[u8]| -> String {
            events(bytes)
                .iter()
                .filter_map(|e| match e {
                    Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                        KeyCode::Char(c) => Some(c),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        assert_eq!(typed(b"\x1b[97:65;2;65u"), "A");
        assert_eq!(typed(b"\x1b[55:47;2;47u"), "/", "de shift+7");
        assert_eq!(typed(b"\x1b[97;65;65u"), "A", "Caps Lock");
        assert_eq!(typed(b"\x1b[97;65u"), "A", "Caps Lock, no text");
        assert_eq!(typed(b"\x1b[113;;64u"), "@", "AltGr");
        assert_eq!(typed(b"\x1b[0;;12354:12356u"), "あい", "IME commit");
        assert_eq!(typed(b"\x1b[0;;101:769u"), "e\u{301}", "compose");
        // Control characters in the text are dropped; the rest is typed.
        assert_eq!(typed(b"\x1b[97;;27:98:7:155:127u"), "b");
        // Only unusable text and no key: nothing at all, not a NUL key.
        for bytes in [&b"\x1b[0;;27u"[..], b"\x1b[0u", b"\x1b[0;;1:2:3u"] {
            assert_eq!(events(bytes), vec![], "{bytes:?}");
        }
        // Unparsable codepoints in the text are skipped, never a panic.
        assert_eq!(typed(b"\x1b[97;;55296:4294967295:99999999999:98u"), "b");
        // A huge text field is cut to MAX_TEXT_CHARS characters.
        let mut long = b"\x1b[0;;".to_vec();
        long.extend(std::iter::repeat_n(&b"97:"[..], 200).flatten());
        long.extend_from_slice(b"97u");
        assert_eq!(typed(&long).chars().count(), MAX_TEXT_CHARS);
        // A release never types, even with (wrongly sent) text.
        assert_eq!(typed(b"\x1b[0;1:3;233u"), "");
        // Hostile numbers and many fields: decoded or dropped, no panic,
        // and the next key survives.
        for bytes in [
            &b"\x1b[97;65536u"[..],
            b"\x1b[97;1:999u",
            b"\x1b[4294967296u",
            b"\x1b[97:4294967295:4294967295;5u",
            b"\x1b[97;5;;;;;;;;;;;;;;;;;;;;;;;;;u",
            b"\x1b[;;u",
            b"\x1b[:::u",
        ] {
            let mut with_next = bytes.to_vec();
            with_next.push(b'z');
            let got = events(&with_next);
            assert_eq!(got.last(), Some(&chr('z')), "{bytes:?}: {got:?}");
        }
    }

    /// Bracketed paste is unchanged by the kitty flags: key reports inside
    /// it are pasted text, never keys.
    #[test]
    fn paste_holding_key_reports_stays_text() {
        assert_eq!(
            events(b"\x1b[200~a\x1b[113;5u\x1b[57442;5u\x1b[201~"),
            vec![Event::Paste("a\x1b[113;5u\x1b[57442;5u".to_owned())]
        );
        let bytes = b"\x1b[200~x\x1b[13u\x1b[201~";
        let cuts: Vec<usize> = (1..bytes.len()).collect();
        assert_eq!(
            events_cut(bytes, cuts),
            vec![Event::Paste("x\x1b[13u".to_owned())]
        );
    }

    /// Every modifier key alone, as kitty and WezTerm report it (WezTerm:
    /// left/right codes only, repeats never marked), press and release,
    /// is a modifier key event, never a character.
    #[test]
    fn every_modifier_alone_is_a_modifier_event() {
        for code in 57441u32..=57454 {
            for suffix in ["u", ";2u", ";5u", ";1:3u", ";5:2u", ";129u", ";65:3u"] {
                let bytes = format!("\x1b[{code}{suffix}");
                match events(bytes.as_bytes()).as_slice() {
                    [Event::Key(k)] => {
                        assert!(matches!(k.code, KeyCode::Modifier(_)), "{bytes:?}: {k:?}")
                    }
                    other => panic!("{bytes:?}: {other:?}"),
                }
            }
        }
        for (code, want) in [
            (57358u32, KeyCode::CapsLock),
            (57359, KeyCode::ScrollLock),
            (57360, KeyCode::NumLock),
        ] {
            let bytes = format!("\x1b[{code};65:3u");
            match events(bytes.as_bytes()).as_slice() {
                [Event::Key(k)] => assert_eq!(k.code, want),
                other => panic!("{bytes:?}: {other:?}"),
            }
        }
    }

    /// With event types on, releases and repeats are marked; text keeps the
    /// report's kind, and a release never types.
    #[test]
    fn report_all_keys_event_types() {
        let kind_of = |bytes: &[u8]| match events(bytes).as_slice() {
            [Event::Key(k)] => Some((k.code, k.kind)),
            _ => None,
        };
        assert_eq!(
            kind_of(b"\x1b[97;1:2;97u"),
            Some((KeyCode::Char('a'), KeyEventKind::Repeat))
        );
        assert_eq!(
            kind_of(b"\x1b[97;1:3u"),
            Some((KeyCode::Char('a'), KeyEventKind::Release))
        );
        assert_eq!(
            kind_of(b"\x1b[13;1:3u"),
            Some((KeyCode::Enter, KeyEventKind::Release))
        );
        assert_eq!(
            kind_of(b"\x1b[127;1:3u"),
            Some((KeyCode::Backspace, KeyEventKind::Release))
        );
        // A release that (wrongly) carries text is still the key's release.
        assert_eq!(
            kind_of(b"\x1b[97;1:3;97u"),
            Some((KeyCode::Char('a'), KeyEventKind::Release))
        );
    }

    /// Ctrl alone (left and right, press and release) is decoded and
    /// reaches the input layer as a modifier key event.
    #[test]
    fn ctrl_alone_is_a_modifier_key_event() {
        let cases: &[(&[u8], ModifierKeyCode, KeyEventKind)] = &[
            (
                b"\x1b[57442;5u",
                ModifierKeyCode::LeftControl,
                KeyEventKind::Press,
            ),
            (
                b"\x1b[57448;5u",
                ModifierKeyCode::RightControl,
                KeyEventKind::Press,
            ),
            (
                b"\x1b[57442;5:2u",
                ModifierKeyCode::LeftControl,
                KeyEventKind::Repeat,
            ),
            (
                b"\x1b[57442;1:3u",
                ModifierKeyCode::LeftControl,
                KeyEventKind::Release,
            ),
            (
                b"\x1b[57448;5:3u",
                ModifierKeyCode::RightControl,
                KeyEventKind::Release,
            ),
        ];
        for (bytes, m, kind) in cases {
            match events(bytes).as_slice() {
                [Event::Key(k)] => {
                    assert_eq!(k.code, KeyCode::Modifier(*m), "{bytes:?}");
                    assert_eq!(k.kind, *kind, "{bytes:?}");
                    assert!(k.modifiers.contains(KeyModifiers::CONTROL), "{bytes:?}");
                }
                other => panic!("{bytes:?}: {other:?}"),
            }
        }
        // A modifier report with no left/right code (only the bits) is
        // still one well-formed event, not garbage.
        assert_eq!(
            events(b"\x1b[57358u"),
            vec![Event::Key(KeyCode::CapsLock.into())]
        );
    }

    /// SGR, normal and rxvt mouse reports decode to the same events crossterm
    /// yields (press/release/drag/scroll, 0-based column/row).
    #[test]
    fn mouse_report_parity() {
        assert_eq!(
            events(b"\x1B[<0;20;10M"),
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 19,
                row: 9,
                modifiers: KeyModifiers::NONE,
            })]
        );
        assert_eq!(
            events(b"\x1B[<0;20;10m"),
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                column: 19,
                row: 9,
                modifiers: KeyModifiers::NONE,
            })]
        );
        // Normal X10 mouse: ESC [ M Cb Cx Cy with +32 bias.
        assert_eq!(
            events(b"\x1B[M\x20\x21\x21"),
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            })]
        );
        // Scroll up (SGR button 64 => number 4).
        assert_eq!(
            events(b"\x1B[<64;5;5M"),
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 4,
                row: 4,
                modifiers: KeyModifiers::NONE,
            })]
        );
    }

    /// A fixed corpus of hostile/truncated sequences: none may panic, and a
    /// clean `Ctrl+Q` appended after the garbage still comes through (resync).
    #[test]
    fn hostile_corpus_never_panics_and_resyncs() {
        let ctrl_q = Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
        let corpus: &[&[u8]] = &[
            b"\x1B",                         // lone ESC
            b"\x1B[",                        // truncated CSI
            b"\x1BO",                        // truncated SS3
            b"\x1B]",                        // OSC start, nothing else
            b"\x1BP",                        // DCS start
            b"\x1B_",                        // APC start
            b"\x1BX",                        // SOS start
            b"\x1B^",                        // PM start
            b"\x1B[<",                       // truncated SGR mouse
            b"\x1B[M",                       // truncated normal mouse
            b"\x1B[M\x20",                   // half a normal mouse
            b"\x1B[200~",                    // paste with no terminator
            b"\x1B[200~partial",             // paste body, no close
            b"\x1B[?",                       // truncated private CSI
            b"\x1B[99999999999999999999;5u", // overflowing param value
            b"\x1B[1;2;3;4;5;6;7;8;9u",      // many params
            b"\x1B[;;;;u",                   // empty params
            b"\x1B[::::u",                   // empty sub-params
            b"\x1B[u",                       // CSI u with no codepoint
            b"\x1B[1114112u",                // codepoint above char::MAX
            b"\x1B[55296u",                  // a UTF-16 surrogate codepoint
            b"\x1B[\x00",                    // embedded NUL in CSI
            b"\x80",                         // lone C1 / stray continuation
            b"\x9B",                         // C1 CSI introducer byte
            b"\xC3",                         // UTF-8 lead, no continuation
            b"\xE2\x82",                     // 3-byte lead, one continuation
            b"\xF0\x9F",                     // 4-byte lead, truncated
            b"\xF8\x80\x80\x80\x80",         // 5-byte (illegal) form
            b"\xED\xA0\x80",                 // CESU-8 surrogate encoding
            b"\xC0\x80",                     // overlong NUL
            b"\xFF\xFE",                     // never-valid lead bytes
        ];
        for junk in corpus {
            // Whole, and split at every interior boundary: neither panics.
            let _ = events(junk);
            let _ = events_cut(junk, (1..junk.len()).collect());
        }
        // Resync: a bad UTF-8 lead drops only itself, so a following key lives
        // (QA-5). Ctrl+Q survives directly after never-valid lead bytes.
        assert_eq!(events(b"\xFF\xFE\x11"), vec![ctrl_q.clone()]);
        assert!(events(b"\xC3\xE2\x82x").contains(&chr('x')));
        // A completed CSI u after overflow/garbage still yields its key.
        assert_eq!(
            events(b"\x1B[99999999999999999999;5u\x1B[A"),
            vec![Event::Key(KeyCode::Up.into())]
        );
        // The ever-growing cases above never deliver a phantom event.
        assert!(events(b"\x1B[200~partial").is_empty());
    }

    /// An unterminated bracketed paste must not grow the buffer without bound:
    /// it is abandoned past [`PASTE_MAX`] (regression for the hardening added
    /// with the fuzz suite; without the cap this grows until an allocation
    /// abort no panic hook can catch).
    #[test]
    fn unterminated_paste_buffer_is_bounded() {
        let mut dec = Decoder::default();
        assert!(dec.feed(b"\x1B[200~", true).is_empty());
        let chunk = vec![b'a'; 1 << 16];
        let mut total = PASTE_START.len();
        while total + chunk.len() <= PASTE_MAX {
            let _ = dec.feed(&chunk, true);
            total += chunk.len();
            assert!(
                dec.buffer.len() <= PASTE_MAX,
                "paste buffer stayed within the cap while filling"
            );
        }
        // One more read pushes it over the cap: the paste is abandoned and the
        // buffer resynced, so it never approaches an abortive allocation.
        let _ = dec.feed(&chunk, true);
        assert!(
            dec.buffer.len() < PASTE_MAX,
            "unterminated paste was abandoned, not grown without bound: {}",
            dec.buffer.len()
        );
    }

    /// A non-paste sequence that never completes is capped tight: feeding a long
    /// run of digits/semicolons (a CSI that never gets its final byte) keeps the
    /// buffer at or below [`MAX_SEQUENCE`], and the decoder always returns.
    #[test]
    fn non_paste_incomplete_sequence_is_capped_tight() {
        let mut dec = Decoder::default();
        let mut blob = Vec::from(&b"\x1B[1"[..]);
        blob.extend(std::iter::repeat_n(b';', 200_000));
        let _ = dec.feed(&blob, true);
        assert!(
            dec.buffer.len() <= MAX_SEQUENCE + 1,
            "buffer bounded by MAX_SEQUENCE: {}",
            dec.buffer.len()
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// No byte string, fed as one read, may panic; the carry buffer always
        /// stays within the caps (bounded memory for any hostile stream).
        #[test]
        fn arbitrary_bytes_never_panic_and_stay_bounded(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let mut dec = Decoder::default();
            let _ = dec.feed(&bytes, false);
            prop_assert!(dec.buffer.len() <= PASTE_MAX + 1);
        }

        /// Escape-heavy streams (biased toward the bytes that drive the parser)
        /// never panic and always leave the buffer bounded, fed whole or split.
        #[test]
        fn escape_heavy_streams_never_panic(
            bytes in proptest::collection::vec(
                prop_oneof![
                    Just(0x1Bu8), Just(b'['), Just(b'O'), Just(b';'), Just(b':'),
                    Just(b'u'), Just(b'~'), Just(b'M'), Just(b'm'), Just(b'<'),
                    Just(b'?'), Just(b'0'), Just(b'9'), Just(0u8), Just(0xFF),
                    Just(0x80), Just(0xC3), any::<u8>(),
                ],
                0..256,
            ),
            cuts in proptest::collection::vec(0usize..256, 0..8),
        ) {
            let whole = {
                let mut dec = Decoder::default();
                dec.feed(&bytes, false)
            };
            // Splitting at arbitrary boundaries (more signalled across them)
            // decodes identically to one whole read.
            let split = events_cut(&bytes, cuts);
            prop_assert_eq!(whole, split);
        }
    }
}
