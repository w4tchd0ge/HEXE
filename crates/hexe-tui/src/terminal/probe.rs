//! Non-blocking terminal capability probes (A6, UX A4 R14, QA-6): the kitty
//! keyboard protocol query (`CSI ? u`), the background colour query
//! (OSC 11) and the graphics queries of the Render view (R2: the kitty
//! graphics query, `CSI 16 t` cell size and `CSI 14 t` window size; Sixel
//! support is read from the DA1 reply's attributes), followed by primary
//! device attributes (`CSI c`) as a sentinel.
//!
//! # Graphics (R2, design `render-tab.md` §4.4)
//!
//! `ratatui-image`'s own detection (`Picker::from_query_stdio`) reads stdin
//! itself; it would be a second reader racing this one (keys typed during
//! startup would be lost or misparsed), so it is never used. The replies
//! land in [`ProbeResult::graphics`] and the app builds its picker from
//! them (`crate::render_view::graphics`). The kitty graphics reply is an
//! APC string (`ESC _ G … ESC \`), parsed and dropped like an OSC reply so
//! it is never replayed as keys.
//!
//! # Inside tmux (renderer audit D4)
//!
//! tmux answers the queries itself and knows no kitty graphics, so the
//! terminal *around* it is asked as well: the same kitty graphics check
//! with another id, wrapped for tmux passthrough
//! ([`KITTY_GRAPHICS_TMUX_QUERY`]). With `allow-passthrough` on, tmux
//! hands it to the outer terminal and types that terminal's answer into
//! the pane, where it is parsed like any other reply
//! ([`GraphicsReplies::kitty_passthrough`]). It comes after tmux's own DA1,
//! so the reader waits for it a little longer ([`PASSTHROUGH_GRACE`]);
//! with passthrough off tmux drops the query and nothing comes. What tmux
//! says about the option is read too, by the reader thread, never the UI
//! thread ([`super::tmux::allow_passthrough`]; read-only, hexe never
//! changes tmux), so "off" is known without waiting. The same thread asks
//! tmux which terminal its client is ([`super::tmux::client`],
//! [`GraphicsReplies::tmux_client`]; run 3 S1): an answer to the kitty
//! query does not say whether that terminal draws Unicode placeholders,
//! the only kitty placement that works through tmux.
//!
//! Sixel inside tmux (run 3 S5): a tmux built with Sixel answers DA1 with
//! `?1;2;4c` whatever terminal is around it, so that reply only says that
//! tmux can parse Sixel ([`GraphicsReplies::tmux_sixel`]). Whether tmux
//! will also hand it on is in the same client answer: the `sixel`
//! terminal feature, which tmux sets from the outer terminal's own DA1
//! ([`super::tmux::Client::sixel`]).
//!
//! # Design
//!
//! The first frame never waits for an answer. The event loop draws, then
//! writes the queries (from the UI thread, so they cannot interleave with a
//! frame) and starts [`spawn_reader`]: a plain thread that reads stdin
//! itself with `poll(2)` timeouts and parses replies with [`ReplyParser`].
//! While it runs, the loop has **no** input reader (`reader::InputReader`), so there is
//! exactly one reader of the terminal; crossterm would otherwise parse the
//! OSC 11 reply (`ESC ] 11 ; rgb:… ESC \`) as `Alt+]` followed by typed
//! characters, i.e. as keystrokes.
//!
//! Every VT-compatible terminal answers DA1, and answers in order, so once
//! the DA1 reply is in, every earlier query has been answered or ignored.
//! The reader then reports [`ProbeEvent::Done`] and exits; only after that
//! does the loop push the kitty flags and create its input reader. A
//! terminal that answers nothing gets [`PROBE_CAP`]. The UI is on screen
//! and live the whole time (QA-6 was a blank screen for 2 s): a background
//! answer is applied the moment it arrives ([`ProbeEvent::Background`]),
//! so a light terminal re-themes after a few milliseconds, and keys typed
//! meanwhile are handed over as they arrive ([`ProbeEvent::Typed`]).
//!
//! Bytes that are not replies (keys typed while the probe runs, including
//! type-ahead from before startup) are decoded by [`typed_events`] into
//! the events crossterm would have produced in legacy mode, so no
//! keystroke is lost, not even `Ctrl+C` (a plain byte in raw mode), and
//! neither is a click or wheel turn (SGR mouse). Only complete input is
//! handed over ([`ReplyParser::take_typed`]): a character split across
//! reads or an unfinished paste waits for its rest or the end of the probe;
//! a lone `Esc` (which may yet start a reply) waits for its rest or one
//! quiet [`READ_SLICE`] ([`ReplyParser::quiet`]). A bracketed paste's body
//! is never parsed for replies. Unrecognised strings are dropped. No terminal mode is changed here: the A2 guarantees
//! (signal handlers, panic hook, `Drop` restore) are untouched, and the
//! thread only ever reads. It stops within [`READ_SLICE`] once the loop
//! drops its receiver (quit, restart into another project).
//!
//! # Late replies
//!
//! A reply that arrives *after* the cap (a terminal slower than
//! [`PROBE_CAP`]) reaches crossterm instead. Late kitty keyboard and DA1
//! replies are internal events there, `CSI … t` replies parse errors;
//! neither surfaces. A late OSC 11 or APC reply would read as `Alt+]` /
//! `Alt+_` and characters, so after a probe that timed out the loop runs
//! input through [`LateReplies`] for [`LATE_WINDOW`]: it holds back a run
//! of events shaped like such a reply, drops it when it is one (applying a
//! late background colour) and lets it through otherwise. A late kitty
//! keyboard reply is lost to crossterm, so the flags stay off.

use std::io;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::theme::color::Rgb;
use crate::theme::detect::parse_x11_color;

/// Kitty keyboard protocol query: the terminal answers `CSI ? flags u`.
pub const KITTY_QUERY: &[u8] = b"\x1b[?u";
/// OSC 11 background colour query: answered with `OSC 11 ; rgb:… ST`.
pub const BACKGROUND_QUERY: &[u8] = b"\x1b]11;?\x1b\\";
/// Primary device attributes: answered by every VT-compatible terminal.
pub const DA1_QUERY: &[u8] = b"\x1b[c";
/// Kitty graphics protocol query: a 1×1 RGB image that is only checked
/// (`a=q`), never stored or shown. Supporting terminals answer
/// `APC G i=31 ; OK ST`; others ignore the APC string.
pub const KITTY_GRAPHICS_QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";
/// [`KITTY_GRAPHICS_QUERY`] for the terminal around tmux: id 32, wrapped
/// for tmux passthrough (`ESC P tmux; … ESC \`, inner ESCs doubled). tmux
/// drops it unless `allow-passthrough` is on.
pub const KITTY_GRAPHICS_TMUX_QUERY: &[u8] =
    b"\x1bPtmux;\x1b\x1b_Gi=32,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\x1b\\\x1b\\";
/// Text area cell size in pixels: answered `CSI 6 ; height ; width t`.
pub const CELL_SIZE_QUERY: &[u8] = b"\x1b[16t";
/// Text area size in pixels: answered `CSI 4 ; height ; width t` (the cell
/// size fallback: divided by the size in cells).
pub const WINDOW_SIZE_QUERY: &[u8] = b"\x1b[14t";

/// Largest plausible cell side, pixels; bigger replies are ignored.
const MAX_CELL_PX: u16 = 512;

/// How long the reader waits for the DA1 sentinel before giving up.
pub const PROBE_CAP: Duration = Duration::from_secs(1);

/// How long after tmux's DA1 the reader still waits for the outer
/// terminal's answer to [`KITTY_GRAPHICS_TMUX_QUERY`] (it travels through
/// tmux twice, so it comes after the sentinel).
pub const PASSTHROUGH_GRACE: Duration = Duration::from_millis(300);

/// Longest single wait for input: how soon typed keys are handed over at
/// the latest after a quiet spell, and how soon the reader notices that
/// the loop no longer listens.
pub const READ_SLICE: Duration = Duration::from_millis(100);

/// How long after a probe that timed out [`LateReplies`] watches input.
pub const LATE_WINDOW: Duration = Duration::from_secs(30);

/// How long [`LateReplies`] holds back events that may be a reply before
/// letting them through. Each byte that still fits the reply restarts the
/// hold ([`LateReplies::push`]), so this bounds the gap *between* a reply's
/// bytes, not the whole reply: a reply that dribbles in over a slow link is
/// held until it finishes or genuinely pauses for this long (QA-138,
/// QA-250). A real `Alt+]`/`Alt+_` the user typed is only ever delayed by
/// one quiet span of this length, never lost.
pub const LATE_HOLD: Duration = Duration::from_millis(200);

/// Longest late reply recognised, in characters after its introducer.
const MAX_LATE_REPLY: usize = 256;

/// Upper bound for the `HEXE_TEST_PROBE_CAP_MS` test override.
const MAX_TEST_CAP: Duration = Duration::from_secs(60);

/// Longest reply kept while incomplete; anything longer is junk.
const MAX_PENDING: usize = 512;

/// Most typed bytes kept for replay; a flood beyond this is dropped.
const MAX_TYPED: usize = 4096;

/// Which questions to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Queries {
    /// Ask for kitty keyboard support.
    pub kitty: bool,
    /// Ask for the background colour.
    pub background: bool,
    /// Ask for graphics support and the cell size (Render view).
    pub graphics: bool,
    /// Inside tmux: with `graphics`, also ask the terminal around it
    /// through passthrough ([`KITTY_GRAPHICS_TMUX_QUERY`]).
    pub tmux: bool,
    /// `$TMUX` is set: this pane's tmux server can be asked for its
    /// `allow-passthrough` ([`super::tmux::allow_passthrough`]).
    pub tmux_server: bool,
}

impl Queries {
    /// True if there is anything to ask.
    pub fn any(self) -> bool {
        self.kitty || self.background || self.graphics
    }

    /// The bytes to write: the queries, then the DA1 sentinel.
    pub fn bytes(self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.kitty {
            out.extend_from_slice(KITTY_QUERY);
        }
        if self.background {
            out.extend_from_slice(BACKGROUND_QUERY);
        }
        if self.graphics {
            out.extend_from_slice(KITTY_GRAPHICS_QUERY);
            if self.tmux {
                out.extend_from_slice(KITTY_GRAPHICS_TMUX_QUERY);
            }
            out.extend_from_slice(CELL_SIZE_QUERY);
            out.extend_from_slice(WINDOW_SIZE_QUERY);
        }
        if self.any() {
            out.extend_from_slice(DA1_QUERY);
        }
        out
    }
}

/// A reply recognised by [`ReplyParser`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// `CSI ? flags u`: the kitty keyboard protocol is supported.
    Kitty,
    /// `OSC 11 ; <colour> ST`: the background colour.
    Background(Rgb),
    /// `APC G i=31 ; <message> ST`: the kitty graphics protocol answered
    /// (`ok` when the message is `OK`); `i=32` for the terminal around
    /// tmux.
    KittyGraphics {
        /// The terminal accepted the query image.
        ok: bool,
        /// The answer to [`KITTY_GRAPHICS_TMUX_QUERY`].
        passthrough: bool,
    },
    /// `CSI 6 ; h ; w t`: one cell is `width` × `height` pixels.
    CellSize {
        /// Pixels.
        width: u16,
        /// Pixels.
        height: u16,
    },
    /// `CSI 4 ; h ; w t`: the text area is `width` × `height` pixels.
    WindowPixels {
        /// Pixels.
        width: u16,
        /// Pixels.
        height: u16,
    },
    /// `CSI ? … c`: the DA1 sentinel; all earlier replies are in.
    DeviceAttributes {
        /// Attribute 4 (Sixel graphics) is listed.
        sixel: bool,
        /// tmux's own reply with Sixel (`?1;2;4c`: class 1, with `4` among
        /// several attributes). Not the outer terminal's word.
        tmux_sixel: bool,
    },
}

/// What the graphics queries learned (R2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GraphicsReplies {
    /// The kitty graphics protocol accepted the query image.
    pub kitty: bool,
    /// DA1 lists Sixel graphics.
    pub sixel: bool,
    /// DA1 was tmux's own reply with Sixel (`?1;2;4c`): this tmux parses
    /// Sixel, and passes it on when its client can draw it
    /// ([`super::tmux::Client::sixel`]).
    pub tmux_sixel: bool,
    /// Cell size in pixels `(width, height)` (`CSI 16 t`).
    pub cell: Option<(u16, u16)>,
    /// Text area size in pixels `(width, height)` (`CSI 14 t`).
    pub window: Option<(u16, u16)>,
    /// The terminal around tmux accepted the query image sent through
    /// passthrough: kitty graphics work there, and passthrough is on.
    pub kitty_passthrough: bool,
    /// tmux's `allow-passthrough` for this pane, when tmux could be asked
    /// (`None`: not inside tmux, not asked, or no answer).
    pub tmux_passthrough: Option<bool>,
    /// The terminal around tmux, as tmux knows its client (`None`: not
    /// inside tmux, not asked, no client attached, or no answer).
    pub tmux_client: Option<super::tmux::Client>,
    /// Whether the tmux server `$TMUX` names lists hexe's terminal among
    /// its panes ([`super::tmux::in_pane`], run 4 R4-5): `Some(false)` when
    /// no server answers there or none of its panes is hexe's (a terminal
    /// started from a tmux pane inherits `$TMUX`); `None`: not asked, or
    /// no answer.
    pub tmux_pane: Option<bool>,
}

/// What the probe learned.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProbeResult {
    /// The kitty keyboard protocol is supported.
    pub kitty: bool,
    /// The background colour, if the terminal told us.
    pub background: Option<Rgb>,
    /// The DA1 sentinel arrived (false: the probe timed out).
    pub answered: bool,
    /// Graphics replies (all empty when not asked).
    pub graphics: GraphicsReplies,
    /// Input that was not a reply and was not handed over as
    /// [`ProbeEvent::Typed`] yet (an unfinished key or paste, a trailing
    /// `Esc`), in the legacy encoding, for [`typed_events`]; at most
    /// [`MAX_TYPED`] bytes.
    pub typed: Vec<u8>,
}

/// Progress reported to the event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeEvent {
    /// The background colour arrived (re-theme now).
    Background(Rgb),
    /// Complete input that was not a reply (keys typed meanwhile), in the
    /// legacy encoding, for [`typed_events`]; handled now, in order.
    Typed(Vec<u8>),
    /// The probe is over and the reader stopped reading stdin.
    Done(ProbeResult),
}

/// Incremental parser for probe replies mixed with other input.
#[derive(Debug, Default)]
pub struct ReplyParser {
    pending: Vec<u8>,
    typed: Vec<u8>,
    discard: Discard,
    /// Inside a bracketed paste: its body is the user's text, never parsed
    /// for replies (a pasted `ESC ] 11 ; …` must neither re-theme nor be
    /// cut out of the paste, a pasted `ESC [ ? … c` must not end the probe).
    paste: bool,
}

/// Start of a bracketed paste.
const PASTE_START: &[u8] = b"\x1b[200~";
/// End of a bracketed paste.
const PASTE_END: &[u8] = b"\x1b[201~";

/// The rest of an over-long sequence that is being thrown away, so its
/// tail is not mistaken for typed keys.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Discard {
    #[default]
    Nothing,
    /// An OSC string, up to BEL or ESC.
    String,
    /// CSI parameters, up to the final byte.
    Csi,
}

impl ReplyParser {
    /// Feeds `bytes`; returns the replies completed by them. Other input is
    /// kept for [`ReplyParser::finish`] (unrecognised strings and malformed
    /// sequences are dropped); an incomplete escape sequence is kept for
    /// the next call.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Reply> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut i = 0;
        let buf = std::mem::take(&mut self.pending);
        match self.discard {
            Discard::Nothing => {}
            Discard::String => match buf.iter().position(|&b| b == 0x07 || b == 0x1b) {
                None => i = buf.len(),
                Some(p) => {
                    self.discard = Discard::Nothing;
                    // BEL ends it; an ESC (ST or the next sequence) is parsed.
                    i = p + usize::from(buf.get(p) == Some(&0x07));
                }
            },
            Discard::Csi => match buf.iter().position(|b| !(0x20..=0x3f).contains(b)) {
                None => i = buf.len(),
                Some(p) => {
                    self.discard = Discard::Nothing;
                    let fin = buf.get(p).is_some_and(|b| (0x40..=0x7e).contains(b));
                    i = p + usize::from(fin);
                }
            },
        }
        while i < buf.len() {
            let rest = buf.get(i..).unwrap_or_default();
            if self.paste {
                if let Some(p) = rest.windows(PASTE_END.len()).position(|w| w == PASTE_END) {
                    self.keep(rest.get(..p).unwrap_or_default());
                    // The terminator always fits, so a paste cut at the
                    // cap still ends and later keys are not stuck behind it.
                    self.typed.extend_from_slice(PASTE_END);
                    self.paste = false;
                    i += p + PASTE_END.len();
                    continue;
                }
                // Hold back what may be the start of a split terminator.
                let hold = (1..PASTE_END.len())
                    .rev()
                    .find(|&k| rest.ends_with(PASTE_END.get(..k).unwrap_or_default()))
                    .unwrap_or(0);
                let body = rest.len().saturating_sub(hold);
                self.keep(rest.get(..body).unwrap_or_default());
                i += body;
                break;
            }
            let Some(esc) = rest.iter().position(|&b| b == 0x1b) else {
                self.keep(rest);
                i = buf.len();
                break;
            };
            self.keep(rest.get(..esc).unwrap_or_default());
            i += esc;
            let at = buf.get(i..).unwrap_or_default();
            match parse_one(at) {
                Parsed::Incomplete => break,
                Parsed::Skip(n) => i += n.max(1),
                Parsed::Input(n) => {
                    let seq = at.get(..n.max(1)).unwrap_or_default();
                    self.keep(seq);
                    self.paste = seq == PASTE_START;
                    i += n.max(1);
                }
                Parsed::Reply(r, n) => {
                    out.push(r);
                    i += n.max(1);
                }
            }
        }
        let rest = buf.get(i..).unwrap_or_default();
        if rest.len() <= MAX_PENDING {
            self.pending.extend_from_slice(rest);
        } else if rest.starts_with(b"\x1b]") || rest.starts_with(b"\x1b_") {
            self.discard = Discard::String;
        } else if rest.starts_with(b"\x1b[") {
            self.discard = Discard::Csi;
        }
        out
    }

    /// The input that was not a reply. A lone trailing ESC is the Esc key;
    /// any other incomplete sequence is dropped.
    pub fn finish(mut self) -> Vec<u8> {
        if self.pending == [0x1b] {
            self.keep(&[0x1b]);
        }
        self.typed
    }

    /// A read slice passed in silence: a lone `Esc` still waiting is the
    /// Esc key (a reply arrives in one write; it does not pause after its
    /// first byte), so it is handed over now. Without this, `Esc` then `j`
    /// typed apart during the probe became `Alt+j`. Returns the input to
    /// hand over (empty when nothing is due).
    pub fn quiet(&mut self) -> Vec<u8> {
        if self.paste {
            return Vec::new();
        }
        if self.pending == [0x1b] {
            self.pending.clear();
            self.keep(&[0x1b]);
        }
        let mut out = self.take_typed();
        if self.typed == [0x1b] {
            out.append(&mut self.typed);
        }
        out
    }

    /// Takes the typed input that is complete so far (see
    /// [`complete_len`]); the rest stays for later reads or
    /// [`ReplyParser::finish`].
    pub fn take_typed(&mut self) -> Vec<u8> {
        let n = complete_len(&self.typed);
        let rest = self.typed.split_off(n);
        std::mem::replace(&mut self.typed, rest)
    }

    fn keep(&mut self, bytes: &[u8]) {
        let room = MAX_TYPED.saturating_sub(self.typed.len());
        let n = room.min(bytes.len());
        self.typed
            .extend_from_slice(bytes.get(..n).unwrap_or_default());
    }
}

enum Parsed {
    /// Need more bytes.
    Incomplete,
    /// Neither a reply nor a key (an unknown string, a malformed
    /// sequence); skip this many bytes.
    Skip(usize),
    /// Not a reply but possibly a key (a CSI or SS3 sequence, an ESC
    /// prefix): keep this many bytes for replay.
    Input(usize),
    /// A reply this many bytes long.
    Reply(Reply, usize),
}

/// Parses the escape sequence at the start of `s` (which starts with ESC).
fn parse_one(s: &[u8]) -> Parsed {
    match s.get(1) {
        None => Parsed::Incomplete,
        Some(b'[') => {
            // CSI: parameter and intermediate bytes (0x20-0x3f), then a
            // final byte (0x40-0x7e). Anything else (e.g. the ESC of the
            // next sequence after a typed `Alt+[`) ends it as malformed, so
            // the parser resyncs there instead of swallowing a reply.
            let Some(end) = s
                .iter()
                .skip(2)
                .position(|b| !(0x20..=0x3f).contains(b))
                .map(|p| p + 2)
            else {
                return Parsed::Incomplete;
            };
            let Some(&last) = s.get(end) else {
                return Parsed::Incomplete;
            };
            if !(0x40..=0x7e).contains(&last) {
                return Parsed::Skip(end);
            }
            let params = s.get(2..end).unwrap_or_default();
            let len = end + 1;
            match (params.first(), last) {
                (Some(b'?'), b'u') => Parsed::Reply(Reply::Kitty, len),
                (Some(b'?'), b'c') => {
                    let attrs = params.get(1..).unwrap_or_default();
                    Parsed::Reply(
                        Reply::DeviceAttributes {
                            sixel: da1_sixel(attrs),
                            tmux_sixel: da1_tmux_sixel(attrs),
                        },
                        len,
                    )
                }
                (_, b't') => match window_report(params) {
                    Some(r) => Parsed::Reply(r, len),
                    // An answer to our `16t`/`14t` with values we do not
                    // use (a cell over 512 px, a zero size): still an
                    // answer, never typed keys (QA R2).
                    None if params.starts_with(b"4;") || params.starts_with(b"6;") => {
                        Parsed::Skip(len)
                    }
                    None => Parsed::Input(len),
                },
                _ => Parsed::Input(len),
            }
        }
        // OSC (`ESC ]`) and APC (`ESC _`): strings up to BEL or ST.
        Some(&kind @ (b']' | b'_')) => {
            let (content, len) = match string_body(s) {
                Ok(v) => v,
                Err(p) => return p,
            };
            let reply = if kind == b']' {
                content
                    .strip_prefix(b"11;")
                    .and_then(parse_x11_color)
                    .map(Reply::Background)
            } else {
                kitty_graphics(content)
            };
            match reply {
                Some(r) => Parsed::Reply(r, len),
                None => Parsed::Skip(len),
            }
        }
        // SS3 (`ESC O x`: F1-F4, application-mode arrows).
        Some(b'O') => match s.get(2) {
            None => Parsed::Incomplete,
            Some(_) => Parsed::Input(3),
        },
        // A stray string terminator (ST), e.g. ending a discarded string.
        // (A typed `Alt+\` here is lost; the price of not replaying junk.)
        Some(b'\\') => Parsed::Skip(2),
        // Esc, or the Alt prefix of the next key.
        Some(_) => Parsed::Input(1),
    }
}

/// The content and full length of the OSC/APC string at the start of `s`
/// (`ESC ] …` or `ESC _ …`, ended by BEL or ST), or how to treat it while
/// it is incomplete or malformed.
fn string_body(s: &[u8]) -> Result<(&[u8], usize), Parsed> {
    let body = s.get(2..).unwrap_or_default();
    let mut j = 0;
    loop {
        match body.get(j) {
            None => return Err(Parsed::Incomplete),
            Some(0x07) => return Ok((body.get(..j).unwrap_or_default(), j + 3)),
            Some(0x1b) => match body.get(j + 1) {
                None => return Err(Parsed::Incomplete),
                Some(b'\\') => return Ok((body.get(..j).unwrap_or_default(), j + 4)),
                // An unterminated string: drop it, resync at this ESC.
                Some(_) => return Err(Parsed::Skip(j + 2)),
            },
            Some(_) => j += 1,
        }
    }
}

/// The kitty graphics reply to our query (`Gi=31;OK`, or `Gi=31;ENOTSUP:…`;
/// `i=32` from the terminal around tmux), `None` for any other APC string.
fn kitty_graphics(content: &[u8]) -> Option<Reply> {
    let rest = content.strip_prefix(b"G")?;
    let semi = rest.iter().position(|&b| b == b';')?;
    let keys = rest.get(..semi)?;
    let message = rest.get(semi + 1..)?;
    let passthrough = keys.split(|&b| b == b',').find_map(|k| match k {
        b"i=31" => Some(false),
        b"i=32" => Some(true),
        _ => None,
    })?;
    Some(Reply::KittyGraphics {
        ok: message == b"OK",
        passthrough,
    })
}

/// Whether DA1 attributes (after the device class) list Sixel (`4`). Only
/// for VT220-class and later replies (class ≥ 60): in a VT100-class reply
/// (`?1;2c`) the numbers mean something else.
fn da1_sixel(params: &[u8]) -> bool {
    let mut nums = params.split(|&b| b == b';');
    let class = nums
        .next()
        .and_then(|c| std::str::from_utf8(c).ok())
        .and_then(|c| c.parse::<u16>().ok());
    class.is_some_and(|c| c >= 60) && nums.any(|n| n == b"4")
}

/// Whether DA1 attributes are what a tmux built with Sixel answers
/// (`1;2;4`, run 3 S5): class 1 and `4` among at least two attributes. A
/// real VT100's `1;4` (its graphics option) is not that. tmux says this
/// whatever terminal is around it, so it only counts together with what
/// tmux knows of its client.
fn da1_tmux_sixel(params: &[u8]) -> bool {
    let mut nums = params.split(|&b| b == b';');
    let attrs: Vec<&[u8]> = match nums.next() {
        Some(b"1") => nums.take(16).collect(),
        _ => return false,
    };
    attrs.len() >= 2 && attrs.contains(&b"4".as_slice())
}

/// `CSI 6 ; h ; w t` or `CSI 4 ; h ; w t` (params without the final byte).
fn window_report(params: &[u8]) -> Option<Reply> {
    let text = std::str::from_utf8(params).ok()?;
    let mut nums = text.split(';').map(|n| n.parse::<u16>().ok());
    let kind = nums.next()??;
    let height = nums.next()??;
    let width = nums.next()??;
    if nums.next().is_some() || width == 0 || height == 0 {
        return None;
    }
    match kind {
        6 if width <= MAX_CELL_PX && height <= MAX_CELL_PX => {
            Some(Reply::CellSize { width, height })
        }
        4 => Some(Reply::WindowPixels { width, height }),
        _ => None,
    }
}

/// Decodes typed input ([`ProbeEvent::Typed`], [`ProbeResult::typed`])
/// into the events crossterm would have produced in legacy mode (the kitty
/// flags are pushed only after the probe): characters, control keys, Alt
/// via ESC prefix, arrows and the other CSI/SS3 keys with modifiers, focus
/// changes, bracketed paste and SGR mouse reports. X10 mouse reports and
/// anything unrecognised are dropped.
pub fn typed_events(bytes: &[u8]) -> Vec<Event> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let (event, n) = decode_one(bytes.get(i..).unwrap_or_default());
        out.extend(event);
        i += n.max(1);
    }
    out
}

/// How many leading bytes of `bytes` (typed input as kept by
/// [`ReplyParser`]) are whole events for [`typed_events`]: it stops before
/// a UTF-8 character, escape sequence or bracketed paste that is not
/// finished yet, and before a trailing lone ESC (`Esc`, or the start of
/// something longer).
pub fn complete_len(bytes: &[u8]) -> usize {
    let mut i = 0;
    while let Some(rest) = bytes.get(i..).filter(|r| !r.is_empty()) {
        match unit_len(rest) {
            Some(n) => i += n.max(1),
            None => break,
        }
    }
    i
}

/// The length of the event at the start of `s` (non-empty) as
/// [`decode_one`] reads it, `None` when it may still grow.
fn unit_len(s: &[u8]) -> Option<usize> {
    let &first = s.first()?;
    if first != 0x1b {
        let width = match first {
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => 1,
        };
        return (s.len() >= width).then_some(width);
    }
    match s.get(1)? {
        0x1b => Some(2),
        b'[' => {
            let end = s
                .iter()
                .skip(2)
                .position(|b| !(0x20..=0x3f).contains(b))
                .map(|p| p + 2)?;
            let len = end + 1;
            let params = s.get(2..end).unwrap_or_default();
            match (params, s.get(end)) {
                (b"200", Some(b'~')) => {
                    const END: &[u8] = b"\x1b[201~";
                    let body = s.get(len..).unwrap_or_default();
                    let p = body.windows(END.len()).position(|w| w == END)?;
                    Some(len + p + END.len())
                }
                (b"", Some(b'M')) => (s.len() >= len + 3).then_some(len + 3),
                _ => Some(len),
            }
        }
        b'O' => s.get(2).map(|_| 3),
        _ => unit_len(s.get(1..).unwrap_or_default()).map(|n| n + 1),
    }
}

fn key(code: KeyCode, mods: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, mods))
}

/// One event from the start of `s` (non-empty) and the bytes it used.
fn decode_one(s: &[u8]) -> (Option<Event>, usize) {
    if s.first() != Some(&0x1b) {
        return decode_plain(s);
    }
    match s.get(1) {
        None => (Some(key(KeyCode::Esc, KeyModifiers::NONE)), 1),
        Some(0x1b) => (Some(key(KeyCode::Esc, KeyModifiers::NONE)), 2),
        Some(b'[') => decode_csi(s),
        Some(b'O') => {
            let code = match s.get(2) {
                Some(b'A') => KeyCode::Up,
                Some(b'B') => KeyCode::Down,
                Some(b'C') => KeyCode::Right,
                Some(b'D') => KeyCode::Left,
                Some(b'H') => KeyCode::Home,
                Some(b'F') => KeyCode::End,
                Some(&c @ b'P'..=b'S') => KeyCode::F(1 + c - b'P'),
                _ => return (None, s.len().min(3)),
            };
            (Some(key(code, KeyModifiers::NONE)), 3)
        }
        Some(_) => {
            let (event, n) = decode_plain(s.get(1..).unwrap_or_default());
            let event = event.map(|e| match e {
                Event::Key(mut k) => {
                    k.modifiers |= KeyModifiers::ALT;
                    Event::Key(k)
                }
                other => other,
            });
            (event, n + 1)
        }
    }
}

/// A byte outside an escape sequence: a control key or a UTF-8 character.
fn decode_plain(s: &[u8]) -> (Option<Event>, usize) {
    let ctrl = KeyModifiers::CONTROL;
    let Some(&b) = s.first() else {
        return (None, 1);
    };
    let event = match b {
        b'\r' => key(KeyCode::Enter, KeyModifiers::NONE),
        b'\t' => key(KeyCode::Tab, KeyModifiers::NONE),
        0x7f => key(KeyCode::Backspace, KeyModifiers::NONE),
        0x00 => key(KeyCode::Char(' '), ctrl),
        0x01..=0x1a => key(KeyCode::Char(char::from(b - 1 + b'a')), ctrl),
        0x1b => key(KeyCode::Esc, KeyModifiers::NONE),
        0x1c..=0x1f => key(KeyCode::Char(char::from(b - 0x1c + b'4')), ctrl),
        _ => {
            let width = match b {
                0x00..=0x7f => 1,
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => return (None, 1),
            };
            let c = s
                .get(..width)
                .and_then(|w| std::str::from_utf8(w).ok())
                .and_then(|w| w.chars().next());
            return match c {
                Some(c) => {
                    let mods = if c.is_uppercase() {
                        KeyModifiers::SHIFT
                    } else {
                        KeyModifiers::NONE
                    };
                    (Some(key(KeyCode::Char(c), mods)), width)
                }
                None => (None, 1),
            };
        }
    };
    (Some(event), 1)
}

/// A CSI sequence (`s` starts with `ESC [`).
fn decode_csi(s: &[u8]) -> (Option<Event>, usize) {
    let Some(end) = s
        .iter()
        .skip(2)
        .position(|b| !(0x20..=0x3f).contains(b))
        .map(|p| p + 2)
    else {
        return (None, s.len());
    };
    let Some(&last) = s.get(end) else {
        return (None, s.len());
    };
    if !(0x40..=0x7e).contains(&last) {
        return (None, end);
    }
    let len = end + 1;
    let params = s.get(2..end).unwrap_or_default();
    if params == b"200" && last == b'~' {
        // Bracketed paste: everything up to `ESC [ 201 ~`.
        const END: &[u8] = b"\x1b[201~";
        let body = s.get(len..).unwrap_or_default();
        let (text, used) = match body.windows(END.len()).position(|w| w == END) {
            Some(p) => (body.get(..p).unwrap_or_default(), p + END.len()),
            None => (body, body.len()),
        };
        let text = String::from_utf8_lossy(text).into_owned();
        return (Some(Event::Paste(text)), len + used);
    }
    if params.is_empty() && last == b'M' {
        // X10 mouse report: three raw bytes follow (dropped).
        return (None, (len + 3).min(s.len()));
    }
    if let Some(sgr) = params.strip_prefix(b"<") {
        return (sgr_mouse(sgr, last == b'm'), len);
    }
    let mut nums = std::str::from_utf8(params)
        .unwrap_or("")
        .split(';')
        .map(|p| p.parse::<u16>().ok());
    let first = nums.next().flatten();
    let mask = nums.next().flatten().unwrap_or(1);
    let mut mods = KeyModifiers::NONE;
    let bits = mask.saturating_sub(1);
    for (bit, m) in [
        (1, KeyModifiers::SHIFT),
        (2, KeyModifiers::ALT),
        (4, KeyModifiers::CONTROL),
    ] {
        if bits & bit != 0 {
            mods |= m;
        }
    }
    let code = match last {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'S' => KeyCode::F(4),
        b'Z' => return (Some(key(KeyCode::BackTab, KeyModifiers::SHIFT)), len),
        b'I' if params.is_empty() => return (Some(Event::FocusGained), len),
        b'O' if params.is_empty() => return (Some(Event::FocusLost), len),
        b'~' => match first {
            Some(1 | 7) => KeyCode::Home,
            Some(2) => KeyCode::Insert,
            Some(3) => KeyCode::Delete,
            Some(4 | 8) => KeyCode::End,
            Some(5) => KeyCode::PageUp,
            Some(6) => KeyCode::PageDown,
            Some(n @ 11..=15) => KeyCode::F(u8::try_from(n - 10).unwrap_or(1)),
            Some(n @ 17..=21) => KeyCode::F(u8::try_from(n - 11).unwrap_or(1)),
            Some(n @ 23..=24) => KeyCode::F(u8::try_from(n - 12).unwrap_or(1)),
            _ => return (None, len),
        },
        // Mouse reports and anything else.
        _ => return (None, len),
    };
    (Some(key(code, mods)), len)
}

/// An SGR mouse report (`CSI < b ; x ; y M`, `m` for a release; `params`
/// without the `<`), as crossterm reports it; `None` when malformed.
fn sgr_mouse(params: &[u8], release: bool) -> Option<Event> {
    let text = std::str::from_utf8(params).ok()?;
    let mut nums = text.split(';').map(|n| n.parse::<u16>().ok());
    let code = nums.next()??;
    let x = nums.next()??;
    let y = nums.next()??;
    if nums.next().is_some() || x == 0 || y == 0 {
        return None;
    }
    // Low two bits and bits 6-7: the button; bit 5: motion.
    let button = (code & 0b11) | ((code & 0b1100_0000) >> 4);
    let motion = code & 0b10_0000 != 0;
    let pressed = |b| {
        if release {
            MouseEventKind::Up(b)
        } else {
            MouseEventKind::Down(b)
        }
    };
    let kind = match (button, motion) {
        (0, false) => pressed(MouseButton::Left),
        (1, false) => pressed(MouseButton::Middle),
        (2, false) => pressed(MouseButton::Right),
        (0, true) => MouseEventKind::Drag(MouseButton::Left),
        (1, true) => MouseEventKind::Drag(MouseButton::Middle),
        (2, true) => MouseEventKind::Drag(MouseButton::Right),
        (3, false) => MouseEventKind::Up(MouseButton::Left),
        (3..=5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return None,
    };
    let mut modifiers = KeyModifiers::NONE;
    for (bit, m) in [
        (0b100, KeyModifiers::SHIFT),
        (0b1000, KeyModifiers::ALT),
        (0b1_0000, KeyModifiers::CONTROL),
    ] {
        if code & bit != 0 {
            modifiers |= m;
        }
    }
    Some(Event::Mouse(MouseEvent {
        kind,
        column: x - 1,
        row: y - 1,
        modifiers,
    }))
}

/// The input side of a probe: reads with a timeout.
pub trait ProbeInput {
    /// Reads into `buf`, waiting at most `timeout`; `Ok(0)` on timeout.
    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
}

/// Reads replies from `input` until the DA1 sentinel or `cap`, reporting
/// through `report` (replies and typed input as they come, then
/// [`ProbeEvent::Done`]). Each wait is at most [`READ_SLICE`]; between
/// waits `cancelled` is asked whether anyone still listens, and the probe
/// ends early (still reporting `Done`) if not. Returns the result also
/// sent as `Done`.
#[cfg(test)]
pub fn run<I: ProbeInput>(
    input: &mut I,
    cap: Duration,
    cancelled: impl Fn() -> bool,
    report: impl FnMut(ProbeEvent),
) -> ProbeResult {
    run_with(input, cap, Duration::ZERO, cancelled, report)
}

/// [`run`] that, after the DA1 sentinel, keeps reading for up to `grace`
/// (never past `cap`) until the terminal around tmux answered
/// [`KITTY_GRAPHICS_TMUX_QUERY`]: that answer comes after tmux's own
/// sentinel. Zero when the query was not sent.
pub fn run_with<I: ProbeInput>(
    input: &mut I,
    cap: Duration,
    grace: Duration,
    cancelled: impl Fn() -> bool,
    mut report: impl FnMut(ProbeEvent),
) -> ProbeResult {
    let mut deadline = Instant::now() + cap;
    let mut parser = ReplyParser::default();
    let mut result = ProbeResult::default();
    // The terminal around tmux answered (whatever it said).
    let mut outer = false;
    let mut buf = [0u8; 256];
    'outer: loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || cancelled() {
            break;
        }
        let n = match input.read_timeout(&mut buf, left.min(READ_SLICE)) {
            Ok(0) => {
                let typed = parser.quiet();
                if !typed.is_empty() {
                    report(ProbeEvent::Typed(typed));
                }
                continue;
            }
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                tracing::warn!("terminal probe: read failed: {e}");
                break;
            }
        };
        for reply in parser.feed(buf.get(..n).unwrap_or_default()) {
            match reply {
                Reply::Kitty => result.kitty = true,
                Reply::Background(rgb) => {
                    result.background = Some(rgb);
                    report(ProbeEvent::Background(rgb));
                }
                Reply::KittyGraphics {
                    ok,
                    passthrough: false,
                } => result.graphics.kitty |= ok,
                Reply::KittyGraphics {
                    ok,
                    passthrough: true,
                } => {
                    result.graphics.kitty_passthrough |= ok;
                    outer = true;
                    if result.answered {
                        break 'outer;
                    }
                }
                Reply::CellSize { width, height } => {
                    result.graphics.cell = Some((width, height));
                }
                Reply::WindowPixels { width, height } => {
                    result.graphics.window = Some((width, height));
                }
                Reply::DeviceAttributes { sixel, tmux_sixel } => {
                    result.graphics.sixel = sixel;
                    result.graphics.tmux_sixel = tmux_sixel;
                    result.answered = true;
                    if grace.is_zero() || outer {
                        break 'outer;
                    }
                    deadline = deadline.min(Instant::now() + grace);
                }
            }
        }
        // Keys typed meanwhile, now rather than at the end of the probe.
        let typed = parser.take_typed();
        if !typed.is_empty() {
            report(ProbeEvent::Typed(typed));
        }
    }
    result.typed = parser.finish();
    report(ProbeEvent::Done(result.clone()));
    result
}

/// The probe's cap: [`PROBE_CAP`], or the hidden QA aid
/// `HEXE_TEST_PROBE_CAP_MS=N` (pty tests; at most [`MAX_TEST_CAP`]).
pub fn probe_cap() -> Duration {
    cap_from(std::env::var("HEXE_TEST_PROBE_CAP_MS").ok().as_deref())
}

fn cap_from(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .map_or(PROBE_CAP, |d| d.min(MAX_TEST_CAP))
}

/// Stdin read with `poll(2)` timeouts; raw reads, so no bytes are left in
/// a userspace buffer that crossterm would not see.
#[cfg(unix)]
#[derive(Debug)]
struct Stdin;

#[cfg(unix)]
impl ProbeInput for Stdin {
    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        use rustix::event::{poll, PollFd, PollFlags, Timespec};
        use std::os::fd::AsFd;
        let stdin = io::stdin();
        let fd = stdin.as_fd();
        let ts = Timespec {
            tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(timeout.subsec_nanos()),
        };
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let ready = poll(&mut fds, Some(&ts))?;
        if ready == 0 {
            return Ok(0);
        }
        let revents = fds[0].revents();
        if !revents.contains(PollFlags::IN) {
            // Hang-up or error without data: stop probing.
            return Err(io::Error::other(format!("stdin poll: {revents:?}")));
        }
        match rustix::io::read(fd, buf)? {
            // Readable but empty: end of file (the terminal hung up). Not a
            // timeout, or the loop would spin until the cap.
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            n => Ok(n),
        }
    }
}

/// Starts the reader thread (`queries` must already be written).
/// Events arrive on the returned channel; the last is always
/// [`ProbeEvent::Done`], sent after the thread stopped reading stdin.
/// Dropping the receiver stops the thread within [`READ_SLICE`].
///
/// Inside tmux with graphics asked about, the thread first reads tmux's
/// `allow-passthrough` (a short `tmux show-options`, bounded) and which
/// terminal its client is (a short `tmux display-message -p`, bounded)
/// and, unless the option is off, waits [`PASSTHROUGH_GRACE`] past the
/// sentinel for the outer terminal's answer.
#[cfg_attr(not(unix), allow(unused_variables))]
pub fn spawn_reader(queries: Queries) -> tokio::sync::mpsc::UnboundedReceiver<ProbeEvent> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    #[cfg(unix)]
    {
        let cap = probe_cap();
        let spawned = std::thread::Builder::new()
            .name("hexe-probe".into())
            .spawn({
                let tx = tx.clone();
                move || {
                    // Run 4 R4-5: an inherited `$TMUX` names a server
                    // that may be dead, or not hexe's: ask it first.
                    let pane = (queries.graphics && queries.tmux_server)
                        .then(|| super::tmux::in_pane(super::tmux::ASK_CAP))
                        .flatten();
                    let through_tmux = queries.graphics && queries.tmux && pane != Some(false);
                    let setting = (through_tmux && queries.tmux_server)
                        .then(|| super::tmux::allow_passthrough(super::tmux::ASK_CAP))
                        .flatten();
                    // Run 3 S1: which terminal is around tmux.
                    let client = (through_tmux && queries.tmux_server)
                        .then(|| super::tmux::client(super::tmux::ASK_CAP))
                        .flatten();
                    let grace = if through_tmux && setting != Some(false) {
                        PASSTHROUGH_GRACE
                    } else {
                        Duration::ZERO
                    };
                    let mut result = run_with(
                        &mut Stdin,
                        cap,
                        grace,
                        || tx.is_closed(),
                        |ev| {
                            let ev = match ev {
                                ProbeEvent::Done(mut r) => {
                                    r.graphics.tmux_passthrough = setting;
                                    r.graphics.tmux_client = client;
                                    r.graphics.tmux_pane = pane;
                                    ProbeEvent::Done(r)
                                }
                                other => other,
                            };
                            let _ = tx.send(ev);
                        },
                    );
                    result.graphics.tmux_passthrough = setting;
                    result.graphics.tmux_client = client;
                    result.graphics.tmux_pane = pane;
                    tracing::info!(
                        kitty = result.kitty,
                        background = ?result.background.map(|c| c.to_string()),
                        answered = result.answered,
                        graphics = ?result.graphics,
                        "terminal probe"
                    );
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("terminal probe thread: {e}");
            let _ = tx.send(ProbeEvent::Done(ProbeResult::default()));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tx.send(ProbeEvent::Done(ProbeResult::default()));
    }
    rx
}

/// Which late reply [`LateReplies`] may be looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateKind {
    /// `Alt+]`: an OSC string (the background colour).
    Osc,
    /// `Alt+_`: an APC string (the kitty graphics reply).
    Apc,
}

/// What [`LateReplies::push`] lets through.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LateOutput {
    /// Events to handle as input, in order.
    pub events: Vec<Event>,
    /// A late background colour reply (re-theme).
    pub background: Option<Rgb>,
}

/// Filters probe replies that reach crossterm after the cap out of the
/// input (see the module docs): the events crossterm makes of
/// `ESC ] 11 ; <colour> ST` (or BEL) and `ESC _ G … ST`.
///
/// Armed by [`LateReplies::arm`] when a probe timed out; does nothing
/// before that and after [`LATE_WINDOW`]. Held events are let through on
/// the first event that does not fit, at [`LateReplies::deadline`]
/// ([`LateReplies::flush`]), or when the run gets too long, so a real
/// `Alt+]` is only ever delayed, never lost.
#[derive(Debug, Default)]
pub struct LateReplies {
    until: Option<Instant>,
    kind: Option<LateKind>,
    held: Vec<Event>,
    text: String,
    /// An `Esc` was held: a `\` next ends the string (ST read in two).
    esc: bool,
    since: Option<Instant>,
}

impl LateReplies {
    /// Starts watching for late replies until `now + LATE_WINDOW`.
    pub fn arm(&mut self, now: Instant) {
        self.until = Some(now + LATE_WINDOW);
    }

    /// Whether late replies are still expected at `now`.
    pub fn armed(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now < u)
    }

    /// When held events must be let through, if any are held.
    pub fn deadline(&self) -> Option<Instant> {
        self.since.map(|s| s + LATE_HOLD)
    }

    /// Lets every held event through (the hold timed out).
    pub fn flush(&mut self) -> Vec<Event> {
        self.kind = None;
        self.text.clear();
        self.esc = false;
        self.since = None;
        std::mem::take(&mut self.held)
    }

    /// Feeds one input event; returns what to handle now.
    pub fn push(&mut self, event: Event, now: Instant) -> LateOutput {
        let mut out = LateOutput::default();
        let Some(kind) = self.kind else {
            match late_intro(&event) {
                Some(kind) if self.armed(now) => {
                    self.kind = Some(kind);
                    self.held.push(event);
                    self.since = Some(now);
                }
                _ => out.events.push(event),
            }
            return out;
        };
        // With the kitty flags a release or a modifier key alone can land
        // between a reply's bytes (the user lets go of a key). It is no
        // input (`input::key_action` ignores it) and no part of the reply:
        // let it through without ending the run, so the reply stays held.
        if matches!(&event, Event::Key(k) if k.kind == KeyEventKind::Release
            || crate::input::is_modifier_only(k))
        {
            out.events.push(event);
            return out;
        }
        let key = match &event {
            Event::Key(k) if k.kind == KeyEventKind::Press => Some((k.code, k.modifiers)),
            _ => None,
        };
        let ends = match key {
            // ST read as one key (`ESC \`), as two (`Esc`, `\`), or BEL
            // (`Ctrl+G`).
            Some((KeyCode::Char('\\'), m)) if m == KeyModifiers::ALT && !self.esc => true,
            Some((KeyCode::Char('\\'), m)) if m == KeyModifiers::NONE && self.esc => true,
            Some((KeyCode::Char('g'), m)) if m == KeyModifiers::CONTROL && !self.esc => true,
            _ => false,
        };
        if ends {
            if let Some(bg) = self.complete(kind) {
                out.background = bg;
                tracing::info!(?kind, "late terminal reply dropped from input");
                self.held.clear();
                self.flush();
                return out;
            }
        } else if !self.esc {
            match key {
                Some((KeyCode::Esc, KeyModifiers::NONE)) => {
                    self.esc = true;
                    self.held.push(event);
                    // The reply is still coming in: restart the hold so a
                    // slow link that trickles it in pieces is not flushed
                    // mid-sequence (QA-138, QA-250).
                    self.since = Some(now);
                    return out;
                }
                Some((KeyCode::Char(c), m))
                    if m.difference(KeyModifiers::SHIFT).is_empty()
                        && (' '..='~').contains(&c)
                        && self.text.len() < MAX_LATE_REPLY =>
                {
                    self.text.push(c);
                    if self.prefix_fits(kind) {
                        self.held.push(event);
                        // Each byte that still fits a reply restarts the
                        // hold, so the 200 ms bounds the gap *between* a
                        // reply's bytes, not the whole reply (QA-138,
                        // QA-250): a reply dribbling in over a slow SSH link
                        // is held until it finishes or truly pauses.
                        self.since = Some(now);
                        return out;
                    }
                }
                _ => {}
            }
        }
        // Not a reply after all: everything held, then this event (which
        // may itself start a reply).
        out.events = self.flush();
        let rest = self.push(event, now);
        out.events.extend(rest.events);
        out
    }

    /// Whether the text so far can still be a reply of `kind`.
    fn prefix_fits(&self, kind: LateKind) -> bool {
        let want: &str = match kind {
            LateKind::Osc => "11;",
            LateKind::Apc => "G",
        };
        let n = self.text.len().min(want.len());
        self.text.get(..n) == want.get(..n)
    }

    /// `Some(background)` when the finished string is a reply of `kind`.
    fn complete(&self, kind: LateKind) -> Option<Option<Rgb>> {
        match kind {
            LateKind::Osc => {
                let colour = self.text.strip_prefix("11;")?;
                Some(parse_x11_color(colour.as_bytes()))
            }
            LateKind::Apc => self.text.starts_with('G').then_some(None),
        }
    }
}

/// `Alt+]` or `Alt+_`: crossterm's reading of `ESC ]` / `ESC _`.
fn late_intro(event: &Event) -> Option<LateKind> {
    let Event::Key(k) = event else { return None };
    if k.modifiers != KeyModifiers::ALT || k.kind != KeyEventKind::Press {
        return None;
    }
    match k.code {
        KeyCode::Char(']') => Some(LateKind::Osc),
        KeyCode::Char('_') => Some(LateKind::Apc),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Scripted input: each step is bytes after a delay, or silence.
    struct Fake {
        steps: VecDeque<Option<Vec<u8>>>,
        reads: usize,
    }

    impl Fake {
        fn new(steps: Vec<Option<&[u8]>>) -> Self {
            Self {
                steps: steps.into_iter().map(|s| s.map(<[u8]>::to_vec)).collect(),
                reads: 0,
            }
        }
    }

    impl ProbeInput for Fake {
        fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
            self.reads += 1;
            match self.steps.pop_front() {
                Some(Some(bytes)) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    Ok(n)
                }
                // Scripted silence: the poll times out (shortened to keep
                // tests fast).
                Some(None) => {
                    std::thread::sleep(timeout.min(Duration::from_millis(5)));
                    Ok(0)
                }
                // The script is over: silent for the whole poll, as a real
                // terminal is. One such read ends a timed-out probe, so a
                // test's cap can be generous without making it slow.
                None => {
                    std::thread::sleep(timeout);
                    Ok(0)
                }
            }
        }
    }

    fn probe(steps: Vec<Option<&[u8]>>, cap: Duration) -> (ProbeResult, Vec<ProbeEvent>) {
        let mut fake = Fake::new(steps);
        let mut events = Vec::new();
        let r = run(&mut fake, cap, || false, |e| events.push(e));
        (r, events)
    }

    /// Everything typed during a probe, as the loop sees it: every
    /// [`ProbeEvent::Typed`], then the rest handed over with `Done`.
    fn typed(events: &[ProbeEvent]) -> Vec<u8> {
        let mut out = Vec::new();
        for e in events {
            match e {
                ProbeEvent::Typed(b) => out.extend_from_slice(b),
                ProbeEvent::Done(r) => out.extend_from_slice(&r.typed),
                ProbeEvent::Background(_) => {}
            }
        }
        out
    }

    #[test]
    fn queries_end_with_the_sentinel() {
        assert_eq!(Queries::default().bytes(), b"");
        assert!(!Queries::default().any());
        let q = Queries {
            kitty: true,
            background: true,
            ..Queries::default()
        };
        assert_eq!(q.bytes(), b"\x1b[?u\x1b]11;?\x1b\\\x1b[c");
        let q = Queries {
            background: true,
            ..Queries::default()
        };
        assert_eq!(q.bytes(), b"\x1b]11;?\x1b\\\x1b[c");
    }

    #[test]
    fn a_kitty_terminal_with_a_light_background() {
        let reply: &[u8] = b"\x1b[?1u\x1b]11;rgb:fbfb/fbfb/fcfc\x1b\\\x1b[?62;22c";
        let (r, ev) = probe(vec![Some(reply)], Duration::from_secs(1));
        let bg = Rgb(0xfb, 0xfb, 0xfc);
        assert_eq!(
            r,
            ProbeResult {
                kitty: true,
                background: Some(bg),
                answered: true,
                graphics: GraphicsReplies::default(),
                typed: Vec::new(),
            }
        );
        assert_eq!(ev, vec![ProbeEvent::Background(bg), ProbeEvent::Done(r)]);
    }

    #[test]
    fn replies_split_across_reads_and_bel_terminated_osc() {
        let (r, ev) = probe(
            vec![
                Some(b"\x1b]11;rgb:00"),
                None,
                Some(b"00/0000/0000\x07\x1b"),
                Some(b"[?6"),
                Some(b"5;1c"),
            ],
            Duration::from_secs(1),
        );
        assert!(r.answered && !r.kitty);
        assert_eq!(r.background, Some(Rgb(0, 0, 0)));
        assert_eq!(ev.len(), 2);
    }

    #[test]
    fn a_legacy_terminal_answers_only_da1() {
        let (r, ev) = probe(vec![Some(b"\x1b[?1;2c")], Duration::from_secs(1));
        assert_eq!(
            r,
            ProbeResult {
                kitty: false,
                background: None,
                answered: true,
                graphics: GraphicsReplies::default(),
                typed: Vec::new(),
            }
        );
        assert_eq!(ev, vec![ProbeEvent::Done(r)]);
    }

    #[test]
    fn no_reply_at_all_times_out_with_defaults() {
        let start = Instant::now();
        let (r, ev) = probe(vec![], Duration::from_millis(40));
        assert!(start.elapsed() >= Duration::from_millis(40));
        // "Did not hang", not a latency budget.
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(r, ProbeResult::default());
        assert_eq!(ev, vec![ProbeEvent::Done(ProbeResult::default())]);
    }

    #[test]
    fn typed_keys_are_kept_for_replay_and_strings_dropped() {
        // Keys typed during the probe, an arrow key, a mouse report, a focus
        // event and an OSC we did not ask about, around the real replies.
        let input: &[u8] =
            b"jk\x1b[A\x1b[<0;5;7M\x1b[I\x1b]10;rgb:ffff/ffff/ffff\x1b\\q\x1b[?0u\x1b[?62c\x03";
        let (r, _) = probe(vec![Some(input)], Duration::from_secs(1));
        assert!(r.kitty && r.answered);
        assert_eq!(r.background, None);
        // Everything but the replies and the OSC string, including the
        // Ctrl+C read in the same chunk as the DA1 reply.
        assert_eq!(r.typed, b"jk\x1b[A\x1b[<0;5;7M\x1b[Iq\x03");
        let none = KeyModifiers::NONE;
        assert_eq!(
            typed_events(&r.typed),
            vec![
                key(KeyCode::Char('j'), none),
                key(KeyCode::Char('k'), none),
                key(KeyCode::Up, none),
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: 4,
                    row: 6,
                    modifiers: none,
                }),
                Event::FocusGained,
                key(KeyCode::Char('q'), none),
                key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            ]
        );
    }

    #[test]
    fn keys_typed_while_a_silent_terminal_times_out_are_kept() {
        // Type-ahead and a lone Esc at the very end (incomplete, kept).
        // The cap only has to outlast three scripted reads (one 5 ms
        // silence): 40 ms, then 400 ms lost the last read under a loaded
        // test run. The cap is now 2 s, and the reads are counted, so a
        // lost one says so instead of showing up as missing bytes.
        let mut fake = Fake::new(vec![Some(b"\x11"), None, Some(b"\x1b")]);
        let mut ev = Vec::new();
        let r = run(&mut fake, Duration::from_secs(2), || false, |e| ev.push(e));
        assert!(fake.steps.is_empty(), "the cap ran out mid-script");
        assert!(!r.answered);
        // Ctrl+Q was handed over at once; the Esc (which might have begun
        // a reply) after a quiet read slice, before `Done`.
        assert_eq!(ev.first(), Some(&ProbeEvent::Typed(b"\x11".to_vec())));
        assert_eq!(ev.get(1), Some(&ProbeEvent::Typed(b"\x1b".to_vec())));
        assert_eq!(r.typed, b"");
        assert_eq!(
            typed_events(&typed(&ev)),
            vec![
                key(KeyCode::Char('q'), KeyModifiers::CONTROL),
                key(KeyCode::Esc, KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn a_typed_alt_bracket_does_not_swallow_the_sentinel() {
        // `Alt+[` is `ESC [`; the DA1 reply right after it must still end
        // the probe (the CSI scan used to take the reply's `ESC [` as the
        // malformed sequence's final byte and lose the sentinel).
        let mut p = ReplyParser::default();
        assert_eq!(
            p.feed(b"\x1b[\x1b[?62c"),
            vec![Reply::DeviceAttributes {
                sixel: false,
                tmux_sixel: false,
            }]
        );
        let mut p = ReplyParser::default();
        assert_eq!(
            p.feed(b"\x1b[1\x1b]11;rgb:ff/ff/ff\x07\x1b[?62c"),
            vec![
                Reply::Background(Rgb(255, 255, 255)),
                Reply::DeviceAttributes {
                    sixel: false,
                    tmux_sixel: false,
                }
            ]
        );
    }

    #[test]
    fn typed_flood_is_capped() {
        let mut p = ReplyParser::default();
        for _ in 0..100 {
            assert!(p.feed(&[b'a'; 1000]).is_empty());
        }
        assert_eq!(p.finish().len(), MAX_TYPED);
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers,
        })
    }

    #[test]
    fn typed_bytes_decode_like_crossterm_legacy() {
        let none = KeyModifiers::NONE;
        let ctrl = KeyModifiers::CONTROL;
        let cases: Vec<(&[u8], Vec<Event>)> = vec![
            (
                b"aZ",
                vec![
                    key(KeyCode::Char('a'), none),
                    key(KeyCode::Char('Z'), KeyModifiers::SHIFT),
                ],
            ),
            (
                b"\r\t\x7f\x00\n",
                vec![
                    key(KeyCode::Enter, none),
                    key(KeyCode::Tab, none),
                    key(KeyCode::Backspace, none),
                    key(KeyCode::Char(' '), ctrl),
                    key(KeyCode::Char('j'), ctrl),
                ],
            ),
            (
                "é€".as_bytes(),
                vec![key(KeyCode::Char('é'), none), key(KeyCode::Char('€'), none)],
            ),
            (
                b"\x1bx\x1b\x10",
                vec![
                    key(KeyCode::Char('x'), KeyModifiers::ALT),
                    key(KeyCode::Char('p'), ctrl | KeyModifiers::ALT),
                ],
            ),
            (b"\x1b\x1b", vec![key(KeyCode::Esc, none)]),
            (
                b"\x1b[1;5C\x1b[3~\x1b[5;2~\x1b[Z\x1bOP\x1b[24~",
                vec![
                    key(KeyCode::Right, ctrl),
                    key(KeyCode::Delete, none),
                    key(KeyCode::PageUp, KeyModifiers::SHIFT),
                    key(KeyCode::BackTab, KeyModifiers::SHIFT),
                    key(KeyCode::F(1), none),
                    key(KeyCode::F(12), none),
                ],
            ),
            (
                b"\x1b[200~a\r\nb\x1b[201~q",
                vec![
                    Event::Paste("a\r\nb".to_owned()),
                    key(KeyCode::Char('q'), none),
                ],
            ),
            // SGR mouse, as crossterm reports it (0-based cells).
            (
                b"\x1b[<0;1;1M\x1b[<0;1;1m\x1b[<65;3;2M\x1b[<35;9;9M\x1b[<16;2;2M",
                vec![
                    mouse(MouseEventKind::Down(MouseButton::Left), 0, 0, none),
                    mouse(MouseEventKind::Up(MouseButton::Left), 0, 0, none),
                    mouse(MouseEventKind::ScrollDown, 2, 1, none),
                    mouse(MouseEventKind::Moved, 8, 8, none),
                    mouse(MouseEventKind::Down(MouseButton::Left), 1, 1, ctrl),
                ],
            ),
            // X10 mouse, malformed SGR mouse (zero or missing coordinates),
            // junk, invalid UTF-8 and truncated sequences: dropped.
            (
                b"\x1b[M !!\x1b[<0;0;1M\x1b[<0;1M\x1b[<99;1;1M\xff\xc3\x1b[99~\x1b[",
                vec![],
            ),
        ];
        for (bytes, want) in cases {
            assert_eq!(typed_events(bytes), want, "{bytes:?}");
        }
    }

    #[test]
    fn decoding_arbitrary_bytes_never_panics() {
        // A cheap exhaustive-ish sweep: every byte pair after each prefix.
        for prefix in [
            &b""[..],
            b"\x1b",
            b"\x1b[",
            b"\x1bO",
            b"\x1b[200~",
            b"\x1b[1;",
        ] {
            for a in 0..=255u8 {
                for b in [0u8, b'~', b'u', 0x1b, 0xff, b'1', b';'] {
                    let mut v = prefix.to_vec();
                    v.extend([a, b]);
                    let _ = typed_events(&v);
                    assert!(complete_len(&v) <= v.len());
                    let mut p = ReplyParser::default();
                    let _ = p.feed(&v);
                    let _ = p.finish();
                }
            }
        }
    }

    #[test]
    fn replies_after_the_sentinel_are_not_read() {
        let mut fake = Fake::new(vec![Some(b"\x1b[?62c"), Some(b"\x1b[?1u")]);
        let r = run(&mut fake, Duration::from_secs(1), || false, |_| {});
        assert!(!r.kitty);
        assert_eq!(fake.reads, 1, "stdin left to crossterm after DA1");
    }

    #[test]
    fn junk_never_panics_or_grows_without_bound() {
        let mut p = ReplyParser::default();
        let mut big = b"\x1b]11;".to_vec();
        big.extend(std::iter::repeat_n(b'x', 4096));
        assert!(p.feed(&big).is_empty());
        assert!(p.pending.len() <= MAX_PENDING);
        // Its tail in later reads is discarded too, not replayed as keys,
        // up to the terminator; then parsing resumes.
        assert!(p.feed(&[b'y'; 3000]).is_empty());
        assert_eq!(
            p.feed(b"zz\x1b\\q\x1b[?62c"),
            vec![Reply::DeviceAttributes {
                sixel: false,
                tmux_sixel: false,
            }]
        );
        assert_eq!(p.finish(), b"q");
        // The same for an over-long CSI and a BEL-terminated string.
        let mut p = ReplyParser::default();
        let mut csi = b"\x1b[".to_vec();
        csi.extend(std::iter::repeat_n(b'1', 1000));
        assert!(p.feed(&csi).is_empty());
        assert!(p.feed(b"2;3").is_empty());
        assert_eq!(p.feed(b"Ra\x1b[?1u"), vec![Reply::Kitty]);
        let mut big = b"\x1b]11;".to_vec();
        big.extend(std::iter::repeat_n(b'x', 1000));
        assert!(p.feed(&big).is_empty());
        assert!(p.feed(b"xx\x07b").is_empty());
        assert_eq!(p.finish(), b"ab");
        for junk in [
            &b"\x1b"[..],
            b"\x1b[",
            b"\x1b]",
            b"\x1b]11;rgb:zz/zz/zz\x1b\\",
            b"\x1b]11;\x1bX",
            b"\xff\xfe\x00",
        ] {
            let mut p = ReplyParser::default();
            let _ = p.feed(junk);
        }
        // An unterminated OSC resyncs at the next ESC.
        let mut p = ReplyParser::default();
        assert_eq!(
            p.feed(b"\x1b]11;rgb:\x1b[?62c"),
            vec![Reply::DeviceAttributes {
                sixel: false,
                tmux_sixel: false,
            }]
        );
    }

    #[test]
    fn graphics_queries_come_before_the_sentinel() {
        let q = Queries {
            graphics: true,
            ..Queries::default()
        };
        assert!(q.any());
        assert_eq!(
            q.bytes(),
            b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[14t\x1b[c"
        );
    }

    /// R2: a kitty terminal's graphics, cell and window replies, then a
    /// DA1 that lists Sixel; nothing leaks into the typed keys.
    #[test]
    fn graphics_replies_are_parsed_and_never_typed() {
        let reply: &[u8] = b"\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[4;480;800tq\x1b[?62;4;22c";
        let (r, _) = probe(vec![Some(reply)], Duration::from_secs(1));
        assert!(r.answered);
        assert_eq!(
            r.graphics,
            GraphicsReplies {
                kitty: true,
                sixel: true,
                cell: Some((10, 20)),
                window: Some((800, 480)),
                ..GraphicsReplies::default()
            }
        );
        assert_eq!(r.typed, b"q");
        // A refusal, split across reads, still ends cleanly and is not OK.
        let (r, _) = probe(
            vec![Some(b"\x1b_Gi=31;ENOTSUP:x"), Some(b"\x1b\\\x1b[?1;2c")],
            Duration::from_secs(1),
        );
        assert!(r.answered && !r.graphics.kitty && !r.graphics.sixel);
        assert!(r.typed.is_empty());
    }

    /// QA R2: a terminal that ignores the graphics queries (answers only
    /// DA1) ends the probe at the sentinel, not the cap; keys typed between
    /// split replies are replayed in order and no reply byte becomes a key.
    #[test]
    fn graphics_queries_on_quiet_terminals_and_type_ahead() {
        let started = std::time::Instant::now();
        let (r, ev) = probe(
            vec![Some(b"j"), None, Some(b"\x1b[?62;22c")],
            Duration::from_secs(60),
        );
        assert!(r.answered);
        // Far under the cap, with room for a loaded machine.
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(r.graphics, GraphicsReplies::default());
        assert_eq!(typed(&ev), b"j");

        let (r, ev) = probe(
            vec![
                Some(b"a\x1b_Gi=31;O"),
                Some(b"K\x1b\\b\x1b[6;2"),
                Some(b"0;10tc\x1b[4;0;0t\x1b[6;600;600td\x1b[?64;4c"),
            ],
            Duration::from_secs(5),
        );
        assert!(r.answered);
        let typed = typed(&ev);
        assert_eq!(typed, b"abcd");
        assert!(r.graphics.kitty && r.graphics.sixel);
        assert_eq!(r.graphics.cell, Some((10, 20)));
        assert_eq!(typed_events(&typed).len(), 4, "{:?}", typed_events(&typed));
    }

    /// Audit D4: inside tmux the outer terminal is asked through
    /// passthrough, before the sentinel; without graphics it is not.
    #[test]
    fn the_outer_terminal_is_asked_through_tmux_passthrough() {
        let q = Queries {
            graphics: true,
            tmux: true,
            ..Queries::default()
        };
        assert_eq!(
            KITTY_GRAPHICS_TMUX_QUERY,
            crate::render_view::image::kitty::wrap(
                b"\x1b_Gi=32,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
                true
            )
        );
        let mut want = KITTY_GRAPHICS_QUERY.to_vec();
        want.extend_from_slice(KITTY_GRAPHICS_TMUX_QUERY);
        want.extend_from_slice(b"\x1b[16t\x1b[14t\x1b[c");
        assert_eq!(q.bytes(), want);
        let q = Queries {
            kitty: true,
            tmux: true,
            ..Queries::default()
        };
        assert_eq!(q.bytes(), b"\x1b[?u\x1b[c", "only with graphics");
    }

    fn probe_with_grace(
        steps: Vec<Option<&[u8]>>,
        cap: Duration,
        grace: Duration,
    ) -> (ProbeResult, Vec<ProbeEvent>) {
        let mut fake = Fake::new(steps);
        let mut events = Vec::new();
        let r = run_with(&mut fake, cap, grace, || false, |e| events.push(e));
        (r, events)
    }

    /// Audit D4: the outer terminal's answer comes after tmux's own
    /// sentinel; the reader waits for it (keys typed meanwhile are kept),
    /// stops when it is in, and gives up after the grace when it never
    /// comes (passthrough off).
    #[test]
    fn the_answer_through_tmux_is_read_after_the_sentinel() {
        let grace = Duration::from_millis(60);
        // The cap and the last grace are far above the bounds, so the bounds
        // leave room for a loaded machine.
        let cap = Duration::from_secs(60);
        // tmux: cell size and DA1 at once; then a key; then the answer.
        let started = Instant::now();
        let (r, ev) = probe_with_grace(
            vec![
                Some(b"\x1b[6;20;10t\x1b[?1;2;4c"),
                Some(b"j"),
                Some(b"\x1b_Gi=32;OK\x1b\\k"),
            ],
            cap,
            grace,
        );
        assert!(r.answered && r.graphics.kitty_passthrough && !r.graphics.kitty);
        assert_eq!(r.graphics.cell, Some((10, 20)));
        assert_eq!(typed(&ev), b"jk", "nothing of the reply is typed");
        assert!(started.elapsed() < Duration::from_secs(20));
        // The answer split across reads, and before the sentinel.
        let (r, ev) = probe_with_grace(
            vec![Some(b"\x1b_Gi=32;O"), Some(b"K\x1b\\"), Some(b"\x1b[?62c")],
            cap,
            grace,
        );
        assert!(r.answered && r.graphics.kitty_passthrough);
        assert!(typed(&ev).is_empty());
        // The outer terminal refuses: an answer all the same.
        let (r, _) = probe_with_grace(
            vec![Some(b"\x1b[?62c"), Some(b"\x1b_Gi=32;ENOTSUP:x\x1b\\")],
            cap,
            grace,
        );
        assert!(r.answered && !r.graphics.kitty_passthrough);
        // Passthrough off: nothing comes; the grace ends the probe, not
        // the cap, and the sentinel still counts as answered.
        let started = Instant::now();
        let (r, ev) = probe_with_grace(vec![Some(b"\x1b[?62c"), Some(b"x")], cap, grace);
        assert!(r.answered && !r.graphics.kitty_passthrough);
        assert_eq!(typed(&ev), b"x");
        let took = started.elapsed();
        assert!(took >= grace && took < Duration::from_secs(20), "{took:?}");
        // The grace never extends the cap.
        let started = Instant::now();
        let (r, _) = probe_with_grace(
            vec![Some(b"\x1b[?62c")],
            Duration::from_millis(40),
            Duration::from_secs(60),
        );
        assert!(r.answered && started.elapsed() < Duration::from_secs(20));
        // No grace (not inside tmux): the sentinel ends it at once, and an
        // id-31 answer is never mistaken for the outer terminal's.
        let (r, _) = probe(
            vec![
                Some(b"\x1b_Gi=31;OK\x1b\\\x1b[?62c"),
                Some(b"\x1b_Gi=32;OK\x1b\\"),
            ],
            cap,
        );
        assert!(r.graphics.kitty && !r.graphics.kitty_passthrough);
    }

    #[test]
    fn graphics_reply_edge_cases() {
        let mut p = ReplyParser::default();
        // Another APC string, a cell report out of range, a zero size, a
        // VT100-class DA1 whose `4` is not Sixel.
        assert_eq!(
            p.feed(b"\x1b_Gi=7;OK\x1b\\\x1b[6;9999;10t\x1b[4;0;0t\x1b[?4;6c"),
            vec![Reply::DeviceAttributes {
                sixel: false,
                tmux_sixel: false,
            }]
        );
        // QA R2: unusable size answers are dropped, not replayed as keys.
        assert_eq!(p.finish(), b"");
        assert!(da1_sixel(b"63;1;2;4;6"));
        assert!(!da1_sixel(b"1;4"));
        assert!(!da1_sixel(b"x;4"));
        // Run 3 S5: tmux's own reply with Sixel is told apart, and is
        // not the terminal's Sixel bit.
        assert!(da1_tmux_sixel(b"1;2;4") && !da1_sixel(b"1;2;4"));
        for not_tmux in ["1;2", "1;4", "1", "", "63;1;2;4;6", "62;4", "x;2;4"] {
            assert!(!da1_tmux_sixel(not_tmux.as_bytes()), "{not_tmux}");
        }
        let mut p = ReplyParser::default();
        assert_eq!(
            p.feed(b"\x1b[?1;2;4c"),
            vec![Reply::DeviceAttributes {
                sixel: false,
                tmux_sixel: true,
            }]
        );
        let (r, _) = probe(vec![Some(b"\x1b[6;18;9t\x1b[?1;2;4c")], PROBE_CAP);
        assert!(r.answered && r.graphics.tmux_sixel && !r.graphics.sixel);
        let (r, _) = probe(vec![Some(b"\x1b[?1;2c")], PROBE_CAP);
        assert!(r.answered && !r.graphics.tmux_sixel && !r.graphics.sixel);
        // An over-long APC string is discarded up to its terminator.
        let mut p = ReplyParser::default();
        let mut big = b"\x1b_G".to_vec();
        big.extend(std::iter::repeat_n(b'x', 2000));
        assert!(p.feed(&big).is_empty());
        assert_eq!(p.feed(b"yy\x1b\\k\x1b[?62c").len(), 1);
        assert_eq!(p.finish(), b"k");
    }

    #[test]
    fn an_erroring_input_ends_the_probe() {
        struct Broken;
        impl ProbeInput for Broken {
            fn read_timeout(&mut self, _: &mut [u8], _: Duration) -> io::Result<usize> {
                Err(io::Error::other("gone"))
            }
        }
        let mut ev = Vec::new();
        let r = run(
            &mut Broken,
            Duration::from_secs(5),
            || false,
            |e| ev.push(e),
        );
        assert_eq!(r, ProbeResult::default());
        assert_eq!(ev, vec![ProbeEvent::Done(r)]);
    }

    /// A6 follow-up: the five terminal behaviours, with keys typed around
    /// the replies. Typed input is handed over as it arrives, before the
    /// probe ends, and never contains reply bytes.
    #[test]
    fn fake_terminals_answer_now_late_never_garbage_or_split() {
        let reply: &[u8] = b"\x1b[?1u\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c";
        let white = Rgb(255, 255, 255);

        // Immediately, with a key typed just before.
        let mut now = b"x".to_vec();
        now.extend_from_slice(reply);
        let (r, ev) = probe(vec![Some(&now)], Duration::from_secs(5));
        assert!(r.answered && r.kitty && r.background == Some(white));
        assert_eq!(typed(&ev), b"x");

        // Late (after silence, still inside the cap): the key typed first
        // is handed over at once, ahead of every reply.
        let (r, ev) = probe(
            vec![Some(b"j"), None, None, None, Some(reply)],
            Duration::from_secs(5),
        );
        assert!(r.answered && r.kitty);
        assert_eq!(ev.first(), Some(&ProbeEvent::Typed(b"j".to_vec())));
        assert_eq!(ev.get(1), Some(&ProbeEvent::Background(white)));
        assert!(matches!(ev.last(), Some(ProbeEvent::Done(d)) if d.typed.is_empty()));

        // Never: the cap ends it, keys still handed over.
        let started = Instant::now();
        let (r, ev) = probe(vec![Some(b"k")], Duration::from_millis(150));
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert!(!r.answered && !r.kitty && r.background.is_none());
        assert_eq!(ev.first(), Some(&ProbeEvent::Typed(b"k".to_vec())));

        // Garbage: unknown strings, a bad colour, junk CSI, a lone ST.
        let (r, ev) = probe(
            vec![
                Some(b"\x1b]11;rgb:zz/zz/zz\x07\x1b]4;1;?\x07\x1b[?\x1b\\"),
                Some(b"\x1b_Gi=9;OK\x1b\\\x1b[?62c"),
            ],
            Duration::from_secs(5),
        );
        assert!(r.answered && r.background.is_none() && !r.graphics.kitty);
        assert_eq!(typed(&ev), b"");

        // Split byte by byte, with a key in the middle: every reply still
        // parsed, the key handed over once, nothing else typed.
        let mut bytes = b"\x1b[?1u\x1b]11;rgb:ffff/ffff/ffff".to_vec();
        bytes.push(b'q');
        bytes.extend_from_slice(b"\x1b\\\x1b[?62;22c");
        // The `q` lands inside the OSC string, so it is part of the
        // (now unparsable) colour, not a key: the reply is dropped.
        let steps: Vec<Option<&[u8]>> = bytes.chunks(1).map(Some).collect();
        let (r, ev) = probe(steps, Duration::from_secs(5));
        assert!(r.answered && r.kitty && r.background.is_none());
        assert_eq!(typed(&ev), b"");
        let mut bytes = b"\x1b[?1u".to_vec();
        bytes.extend_from_slice("é".as_bytes());
        bytes.extend_from_slice(b"\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;22c");
        let steps: Vec<Option<&[u8]>> = bytes.chunks(1).map(Some).collect();
        let (r, ev) = probe(steps, Duration::from_secs(5));
        assert!(r.answered && r.kitty && r.background == Some(white));
        // The two bytes of `é` arrived apart and were handed over whole.
        assert_eq!(
            ev.first(),
            Some(&ProbeEvent::Typed("é".as_bytes().to_vec()))
        );
        assert_eq!(typed(&ev), "é".as_bytes());
    }

    #[test]
    fn only_whole_events_are_handed_over() {
        for (bytes, n) in [
            (&b"ab"[..], 2),
            (b"a\xc3", 1),
            (b"a\x1b", 1),
            (b"a\x1b[", 1),
            (b"a\x1b[1;5", 1),
            (b"a\x1b[1;5Cb", 8),
            (b"\x1bO", 0),
            (b"\x1bOPz", 4),
            (b"\x1bx\x1b", 2),
            (b"\x1b\xe2\x82", 0),
            (b"\x1b[200~abc", 0),
            (b"\x1b[200~abc\x1b[201~d", 16),
            (b"\x1b[M !", 0),
            (b"\x1b[M !!q", 7),
        ] {
            assert_eq!(complete_len(bytes), n, "{bytes:?}");
        }
        let mut p = ReplyParser::default();
        assert!(p.feed(b"a\x1b[200~xy").is_empty());
        assert_eq!(p.take_typed(), b"a");
        assert!(p.feed(b"z\x1b[201~").is_empty());
        assert_eq!(p.take_typed(), b"\x1b[200~xyz\x1b[201~");
        assert_eq!(p.finish(), b"");
    }

    /// The reader stops soon after the loop stops listening.
    #[test]
    fn a_cancelled_probe_stops_reading() {
        let started = Instant::now();
        let mut fake = Fake::new(vec![]);
        let mut ev = Vec::new();
        let r = run(&mut fake, Duration::from_secs(30), || true, |e| ev.push(e));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(fake.reads, 0);
        assert!(!r.answered);
        assert_eq!(ev, vec![ProbeEvent::Done(r)]);
    }

    #[test]
    fn the_test_cap_override_is_bounded() {
        assert_eq!(cap_from(None), PROBE_CAP);
        assert_eq!(cap_from(Some("x")), PROBE_CAP);
        assert_eq!(cap_from(Some("250")), Duration::from_millis(250));
        assert_eq!(cap_from(Some("99999999")), MAX_TEST_CAP);
    }

    /// Feeds crossterm-like events (the legacy decoding of `bytes`).
    fn late(filter: &mut LateReplies, bytes: &[u8], now: Instant) -> LateOutput {
        let mut out = LateOutput::default();
        for e in typed_events(bytes) {
            let o = filter.push(e, now);
            out.events.extend(o.events);
            out.background = out.background.or(o.background);
        }
        out
    }

    /// Replies after the cap reach crossterm as `Alt+]`/`Alt+_` and
    /// characters: dropped, and a late colour still re-themes.
    #[test]
    fn late_replies_are_dropped_from_input() {
        let t = Instant::now();
        let mut f = LateReplies::default();
        // Not armed (the probe was answered): everything passes.
        let out = late(&mut f, b"\x1b]11;rgb:ffff/ffff/ffff\x07", t);
        assert_eq!(out.events.len(), 23);
        assert_eq!(f.deadline(), None);

        f.arm(t);
        for (bytes, bg) in [
            (
                &b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"[..],
                Some(Rgb(255, 255, 255)),
            ),
            (b"\x1b]11;rgb:0000/0000/0000\x07", Some(Rgb(0, 0, 0))),
            (b"\x1b]11;nonsense\x07", None),
            (b"\x1b_Gi=31;OK\x1b\\", None),
            (b"\x1b_Gi=31;ENOTSUP:no\x1b\\", None),
        ] {
            let out = late(&mut f, bytes, t);
            assert!(out.events.is_empty(), "{bytes:?}: {:?}", out.events);
            assert_eq!(out.background, bg, "{bytes:?}");
            assert_eq!(f.deadline(), None);
        }
        // ST read in two (`Esc`, then `\`).
        let mut out = late(&mut f, b"\x1b]11;rgb:ffff/ffff/ffff", t);
        out.events
            .extend(f.push(key(KeyCode::Esc, KeyModifiers::NONE), t).events);
        let o = f.push(key(KeyCode::Char('\\'), KeyModifiers::NONE), t);
        assert!(out.events.is_empty() && o.events.is_empty());
        assert_eq!(o.background, Some(Rgb(255, 255, 255)));

        // A real `Alt+]` followed by keys: let through, in order.
        let out = late(&mut f, b"\x1b]ab", t);
        let alt = KeyModifiers::ALT;
        assert_eq!(
            out.events,
            vec![
                key(KeyCode::Char(']'), alt),
                key(KeyCode::Char('a'), KeyModifiers::NONE),
                key(KeyCode::Char('b'), KeyModifiers::NONE),
            ]
        );
        // `Alt+]` alone is held, then let through at the deadline.
        let out = late(&mut f, b"\x1b]", t);
        assert!(out.events.is_empty());
        assert_eq!(f.deadline(), Some(t + LATE_HOLD));
        assert_eq!(f.flush(), vec![key(KeyCode::Char(']'), alt)]);
        // A mouse event or Enter mid-way ends the hold.
        let out = late(&mut f, b"\x1b]11\r", t);
        assert_eq!(out.events.len(), 4);
        // Over-long: let through, never held without bound.
        let mut long = b"\x1b]11;".to_vec();
        long.extend(std::iter::repeat_n(b'f', 600));
        let out = late(&mut f, &long, t);
        assert_eq!(out.events.len(), 604);
        assert_eq!(f.deadline(), None);
        // Two introducers in a row: the first is let through, the second
        // still recognised.
        let out = late(&mut f, b"\x1b]\x1b]11;rgb:ff/ff/ff\x07", t);
        assert_eq!(out.events, vec![key(KeyCode::Char(']'), alt)]);
        assert_eq!(out.background, Some(Rgb(255, 255, 255)));

        // After the window, nothing is held.
        let later = t + LATE_WINDOW;
        assert!(!f.armed(later));
        let out = late(&mut f, b"\x1b]11;rgb:ff/ff/ff\x07", later);
        assert_eq!(out.events.len(), 17);
    }

    /// `hexe launch` (kitty flags 31): a key release or a modifier key on
    /// its own arriving between a late reply's bytes is let through (it is
    /// no action) without flushing the held reply into the input.
    #[test]
    fn a_release_inside_a_late_reply_does_not_leak_it() {
        let t = Instant::now();
        let mut f = LateReplies::default();
        f.arm(t);
        let mut out = late(&mut f, b"\x1b]11;rgb:ff", t);
        // Decoded as the steady-state reader does (kitty `CSI u`).
        let inert = crate::terminal::decode::Decoder::default()
            .feed(b"\x1b[97;1:3u\x1b[57441;2u\x1b[57441;1:3u", false);
        assert_eq!(inert.len(), 3);
        for e in inert {
            let o = f.push(e, t);
            assert_eq!(o.background, None);
            out.events.extend(o.events);
        }
        let end = late(&mut f, b"/ff/ff\x07", t);
        assert_eq!(end.background, Some(Rgb(255, 255, 255)));
        out.events.extend(end.events);
        assert_eq!(out.events.len(), 3, "{:?}", out.events);
        assert!(out.events.iter().all(|e| matches!(e, Event::Key(k)
            if k.kind == KeyEventKind::Release || crate::input::is_modifier_only(k))));
    }

    /// QA-138 / QA-250: a terminal answers after the cap, in pieces further
    /// apart than a single [`LATE_HOLD`] — a slow, jittery link. Each piece
    /// that still fits the reply restarts the hold, so the event loop (which
    /// only flushes held events at [`LateReplies::deadline`]) never lets the
    /// partial reply through as keystrokes, and the colour still re-themes.
    #[test]
    fn a_late_reply_trickling_slower_than_one_hold_is_still_dropped() {
        let t0 = Instant::now();
        let hold = LATE_HOLD;
        // Three writes of one OSC 11 reply and one APC graphics reply, each
        // a gap of 150 ms — longer in total than one 200 ms hold.
        for pieces in [
            vec![
                &b"\x1b]11;rgb:ffff/ff"[..],
                b"ff/ffff\x1b",
                b"\\", // ST split as Esc then '\'
            ],
            vec![&b"\x1b_Gi="[..], b"31;O", b"K\x1b\\"],
        ] {
            let mut f = LateReplies::default();
            f.arm(t0);
            let mut now = t0;
            let mut gap = 0u64;
            let mut background = None;
            for (i, piece) in pieces.iter().enumerate() {
                let out = late(&mut f, piece, now);
                background = background.or(out.background);
                let last = i + 1 == pieces.len();
                assert!(out.events.is_empty(), "{piece:?} leaked {:?}", out.events);
                if last {
                    // The whole reply is in: it was dropped, nothing held.
                    assert_eq!(f.deadline(), None);
                } else {
                    // Still mid-reply: the hold always ends *after* the
                    // next 150 ms write, so the loop never flushes between
                    // pieces (before the fix the deadline stayed at
                    // `t0 + hold` and the loop flushed the partial text).
                    let deadline = f.deadline().expect("held");
                    assert_eq!(deadline, now + hold);
                    gap += 150;
                    now = t0 + Duration::from_millis(gap);
                    assert!(now < deadline, "a 150 ms gap outlasts the hold");
                }
            }
            // The OSC reply re-themes; the APC one just vanishes.
            assert_eq!(background.is_some(), pieces[0].starts_with(b"\x1b]"));
        }
    }

    /// QA A6 review: a bracketed paste during the probe is the user's
    /// text. A pasted OSC 11 used to re-theme and be cut out of the paste;
    /// a pasted DA1 ended the probe early, so the real replies then reached
    /// crossterm with the late filter unarmed and became keystrokes.
    #[test]
    fn a_paste_during_the_probe_is_never_parsed_for_replies() {
        let body: &[u8] = b"x\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62c\x1b[?1u\x1b_Gi=31;OK\x1b\\y";
        let mut paste = b"\x1b[200~".to_vec();
        paste.extend_from_slice(body);
        paste.extend_from_slice(b"\x1b[201~");
        let mut all = paste.clone();
        all.extend_from_slice(b"\x1b[?62c");
        // Whole, and split at every byte.
        for chunk in [all.len(), 1, 2, 3, 5, 7] {
            let steps: Vec<Option<&[u8]>> = all.chunks(chunk).map(Some).collect();
            let (r, ev) = probe(steps, Duration::from_secs(5));
            assert!(r.answered && !r.kitty, "chunk {chunk}");
            assert_eq!(r.background, None, "chunk {chunk}");
            assert!(!r.graphics.kitty, "chunk {chunk}");
            assert_eq!(typed(&ev), paste, "chunk {chunk}");
            assert_eq!(
                typed_events(&typed(&ev)),
                vec![Event::Paste(String::from_utf8_lossy(body).into_owned())]
            );
        }
        // A terminator split across reads, after a body ending in ESC.
        let mut p = ReplyParser::default();
        assert!(p.feed(b"\x1b[200~a\x1b").is_empty());
        assert!(p.feed(b"\x1b[20").is_empty());
        assert!(p.feed(b"1~\x1b[?1u").contains(&Reply::Kitty));
        assert_eq!(p.take_typed(), b"\x1b[200~a\x1b\x1b[201~");
    }

    /// QA A6 review: a paste beyond the typed cap still ends, so the keys
    /// typed after it are handed over instead of waiting behind it.
    #[test]
    fn an_oversized_paste_still_ends() {
        let mut p = ReplyParser::default();
        let mut big = b"\x1b[200~".to_vec();
        big.extend(std::iter::repeat_n(b'a', MAX_TYPED * 2));
        let _ = p.feed(&big);
        assert!(p.typed.len() <= MAX_TYPED);
        let _ = p.feed(b"\x1b[201~q");
        let got = p.take_typed();
        assert!(got.ends_with(b"\x1b[201~"), "{:?}", &got[got.len() - 8..]);
        assert!(p.typed.len() <= MAX_TYPED + PASTE_END.len());
        // `q` was dropped with the flood (the cap was full); the next read
        // is handed over again.
        let _ = p.feed(b"z");
        assert_eq!(p.take_typed(), b"z");
    }

    /// The events the loop handles: each [`ProbeEvent::Typed`] and the
    /// rest from `Done` decoded on its own, as `replay_typed` does.
    fn typed_keys(events: &[ProbeEvent]) -> Vec<Event> {
        let mut out = Vec::new();
        for e in events {
            match e {
                ProbeEvent::Typed(b) => out.extend(typed_events(b)),
                ProbeEvent::Done(r) => out.extend(typed_events(&r.typed)),
                ProbeEvent::Background(_) => {}
            }
        }
        out
    }

    /// QA A6 review: `Esc` then a key typed apart during the probe stays
    /// `Esc`, key (it used to become `Alt+key`); in one read it is `Alt+key`,
    /// as crossterm reads it.
    #[test]
    fn esc_then_a_key_typed_apart_is_not_alt() {
        let none = KeyModifiers::NONE;
        let (r, ev) = probe(
            vec![Some(b"\x1b"), None, Some(b"j"), Some(b"\x1b[?62c")],
            Duration::from_secs(5),
        );
        assert!(r.answered);
        assert_eq!(ev.first(), Some(&ProbeEvent::Typed(b"\x1b".to_vec())));
        assert_eq!(
            typed_keys(&ev),
            vec![key(KeyCode::Esc, none), key(KeyCode::Char('j'), none)]
        );
        // Esc right before a reply, then a quiet slice: still Esc.
        let (_, ev) = probe(
            vec![Some(b"\x1b\x1b[?1u"), None, Some(b"k\x1b[?62c")],
            Duration::from_secs(5),
        );
        assert_eq!(
            typed_keys(&ev),
            vec![key(KeyCode::Esc, none), key(KeyCode::Char('k'), none)]
        );
        // Alt+j in one read.
        let (_, ev) = probe(vec![Some(b"\x1bj\x1b[?62c")], Duration::from_secs(5));
        assert_eq!(
            typed_keys(&ev),
            vec![key(KeyCode::Char('j'), KeyModifiers::ALT)]
        );
        // A quiet slice inside a paste does not cut it.
        let (_, ev) = probe(
            vec![Some(b"\x1b[200~a\x1b"), None, Some(b"[201~\x1b[?62c")],
            Duration::from_secs(5),
        );
        assert_eq!(typed_keys(&ev), vec![Event::Paste("a".into())]);
    }

    mod props {
        use super::super::*;
        use proptest::prelude::*;

        /// Typed input that has one reading regardless of how it is split
        /// (no bare Esc, no `Alt+` of a sequence introducer).
        fn key_bytes() -> impl Strategy<Value = Vec<u8>> {
            prop_oneof![
                any::<char>()
                    .prop_filter("not ESC", |c| *c != '\x1b')
                    .prop_map(|c| c.to_string().into_bytes()),
                (0x01u8..=0x1a).prop_map(|b| vec![b]),
                (b'a'..=b'z').prop_map(|b| vec![0x1b, b]),
                prop::sample::select(vec![
                    &b"\x1b[A"[..],
                    b"\x1b[1;5C",
                    b"\x1b[3~",
                    b"\x1bOP",
                    b"\x1b[I",
                    b"\x1b[Z",
                ])
                .prop_map(<[u8]>::to_vec),
                (0u16..64, 1u16..300, 1u16..300)
                    .prop_map(|(b, x, y)| { format!("\x1b[<{b};{x};{y}M").into_bytes() }),
                prop::collection::vec(any::<u8>(), 0..40).prop_map(|body| {
                    let mut v = b"\x1b[200~".to_vec();
                    // Any bytes but the terminator (its ESC only ever
                    // starts it, so dropping ESCs before `[201~` is enough).
                    let mut body = body;
                    while let Some(p) = body.windows(PASTE_END.len()).position(|w| w == PASTE_END) {
                        body.remove(p);
                    }
                    v.extend(body);
                    v.extend_from_slice(PASTE_END);
                    v
                }),
            ]
        }

        fn reply_bytes() -> impl Strategy<Value = (Vec<u8>, Reply)> {
            prop_oneof![
                Just((b"\x1b[?1u".to_vec(), Reply::Kitty)),
                (any::<u8>(), any::<u8>(), any::<u8>(), any::<bool>()).prop_map(
                    |(r, g, b, bel)| {
                        let end = if bel { "\x07" } else { "\x1b\\" };
                        (
                            format!("\x1b]11;rgb:{r:02x}/{g:02x}/{b:02x}{end}").into_bytes(),
                            Reply::Background(Rgb(r, g, b)),
                        )
                    }
                ),
                Just((
                    b"\x1b_Gi=31;OK\x1b\\".to_vec(),
                    Reply::KittyGraphics {
                        ok: true,
                        passthrough: false
                    }
                )),
                Just((
                    b"\x1b_Gi=32;OK\x1b\\".to_vec(),
                    Reply::KittyGraphics {
                        ok: true,
                        passthrough: true
                    }
                )),
                (1u16..=512, 1u16..=512).prop_map(|(h, w)| (
                    format!("\x1b[6;{h};{w}t").into_bytes(),
                    Reply::CellSize {
                        width: w,
                        height: h
                    }
                )),
                Just((
                    b"\x1b[?62;4c".to_vec(),
                    Reply::DeviceAttributes {
                        sixel: true,
                        tmux_sixel: false,
                    }
                )),
            ]
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(512))]

            /// Arbitrary bytes, split anywhere: no panic, bounded buffers,
            /// and only whole events are handed over.
            #[test]
            fn arbitrary_streams_stay_bounded(
                bytes in prop::collection::vec(any::<u8>(), 0..3000),
                cuts in prop::collection::vec(1usize..64, 1..20),
                quiet in prop::collection::vec(any::<bool>(), 1..20),
            ) {
                let mut p = ReplyParser::default();
                let mut i = 0;
                let mut k = 0;
                while i < bytes.len() {
                    let n = cuts[k % cuts.len()].min(bytes.len() - i);
                    let _ = p.feed(&bytes[i..i + n]);
                    prop_assert!(p.pending.len() <= MAX_PENDING);
                    prop_assert!(p.typed.len() <= MAX_TYPED + PASTE_END.len());
                    let q = quiet[k % quiet.len()];
                    let got = if q { p.quiet() } else { p.take_typed() };
                    // Whole events; after a quiet slice, plus a lone Esc.
                    let whole = complete_len(&got);
                    prop_assert!(
                        whole == got.len()
                            || (q && whole + 1 == got.len() && got.last() == Some(&0x1b))
                    );
                    let _ = typed_events(&got);
                    i += n;
                    k += 1;
                }
                let rest = p.finish();
                prop_assert!(rest.len() <= MAX_TYPED + PASTE_END.len());
                let _ = typed_events(&rest);
            }

            /// Keys and replies interleaved, split anywhere: every reply is
            /// recognised, and the typed bytes handed over are exactly the
            /// keys, in order (none lost, duplicated or made of a reply).
            #[test]
            fn keys_and_replies_separate_at_any_split(
                tokens in prop::collection::vec(
                    prop_oneof![
                        key_bytes().prop_map(|k| (k, None)),
                        reply_bytes().prop_map(|(b, r)| (b, Some(r))),
                    ],
                    0..40,
                ),
                cuts in prop::collection::vec(1usize..32, 1..20),
            ) {
                let mut stream = Vec::new();
                let mut keys = Vec::new();
                let mut replies = Vec::new();
                for (bytes, reply) in &tokens {
                    stream.extend_from_slice(bytes);
                    match reply {
                        Some(r) => replies.push(*r),
                        None => keys.extend_from_slice(bytes),
                    }
                }
                let mut p = ReplyParser::default();
                let mut got_keys = Vec::new();
                let mut got_replies = Vec::new();
                let mut i = 0;
                let mut k = 0;
                while i < stream.len() {
                    let n = cuts[k % cuts.len()].min(stream.len() - i);
                    got_replies.extend(p.feed(&stream[i..i + n]));
                    got_keys.extend(p.take_typed());
                    i += n;
                    k += 1;
                }
                got_keys.extend(p.finish());
                prop_assert_eq!(got_replies, replies);
                prop_assert_eq!(got_keys, keys);
            }

            /// Late-reply filter: input that cannot end a reply (no ST, no
            /// BEL) comes out unchanged and in order, whatever it starts.
            #[test]
            fn late_filter_never_eats_non_replies(
                bytes in prop::collection::vec(
                    prop_oneof![
                        Just(0x1bu8), Just(b']'), Just(b'_'), Just(b'1'), Just(b';'),
                        Just(b'G'), Just(b'r'), Just(b'\r'), any::<u8>(),
                    ],
                    0..200,
                ),
            ) {
                let events: Vec<Event> = typed_events(&bytes)
                    .into_iter()
                    .filter(|e| !matches!(e, Event::Key(k) if matches!(
                        (k.code, k.modifiers),
                        (KeyCode::Char('\\'), _) | (KeyCode::Char('g'), KeyModifiers::CONTROL)
                    )))
                    .collect();
                let t = Instant::now();
                let mut f = LateReplies::default();
                f.arm(t);
                let mut out = Vec::new();
                for e in events.clone() {
                    let o = f.push(e, t);
                    prop_assert_eq!(o.background, None);
                    out.extend(o.events);
                    prop_assert!(f.held.len() <= MAX_LATE_REPLY + 2);
                }
                out.extend(f.flush());
                prop_assert_eq!(out, events);
            }
        }
    }
}
