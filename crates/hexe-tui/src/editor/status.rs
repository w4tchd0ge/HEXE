//! Cursor position, caveat and encoding indicator (docs/ux/editor.md §6):
//!
//! ```text
//! Ln 7, Col 12 · offset 52   Chunked body · framing shown as-is   JSON · utf-8 · CRLF
//! ```
//!
//! In front of it, once vim mode was switched on, the mode the keys are in:
//! `HEXE`, `VIM · NORMAL 3d` (docs/ux/editor-vim.md §7).
//!
//! [`EditorStatus::line`] fits the three segments to a width in the spec's
//! narrowing order, so the editor's own status row and a host drawing the
//! status into its pane border look the same.

use hexe_core::http::{
    BinaryKind, BodyKind, Bom, ContentCoding, Detection, HttpMessage, LineEndingStyle, Span,
};
use ratatui::style::Style;
use ratatui::text::{Line, Span as TextSpan};

use hexe_core::http::display::is_hidden_char;

use super::pretty::{Pretty, PrettyMiss};
use super::vim::ModeChip;
use super::Editor;
use crate::theme::Theme;

/// Most body bytes inspected to name the text encoding.
const CHARSET_SNIFF: usize = 64 * 1024;
/// Least room a truncated caveat keeps (including the `…`).
const MIN_CAVEAT: usize = 12;
/// Cells between segments.
const GAP: usize = 3;

/// What the status row shows; also available to the shell's status bar and
/// to bordered hosts that draw it in their pane border ([`Self::line`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorStatus {
    /// Which keys the editor reads (HEXE's or vim's), once that is worth
    /// saying ([`Editor::mode_chip`]).
    pub mode: Option<ModeChip>,
    /// One-based line of the caret.
    pub line: usize,
    /// One-based display column of the caret (byte in row for hex rows).
    pub col: usize,
    /// Byte offset of the caret.
    pub offset: usize,
    /// Message length in bytes.
    pub len: usize,
    /// The selection, if any.
    pub selection: Option<Span>,
    /// Body kind, charset and head line endings, e.g. `JSON · utf-8 · CRLF`.
    pub detection: String,
    /// Why the body is shown the way it is (hex, encoded, chunked, …).
    pub hint: Option<String>,
    /// The editor refuses edits.
    pub read_only: bool,
    /// Body kind with codings, e.g. `HTML (gzip)` (part of `detection`).
    pub kind: String,
    /// Lower-case charset, `non-UTF-8`, or none (part of `detection`).
    pub charset: Option<String>,
    /// Head line endings: `CRLF`, `LF`, `mixed CRLF/LF` or `no line ending`.
    pub line_endings: &'static str,
    /// The line endings deserve a warning (an HTTP head should be CRLF).
    pub line_endings_warn: bool,
}

impl EditorStatus {
    /// `Ln 3, Col 14 · offset 52`, plus `· 12 B selected`. The message's
    /// size is not here: the pane's bottom bar is its one home (F5).
    pub fn position(&self) -> String {
        let mut s = format!(
            "Ln {}, Col {} · offset {}",
            self.line, self.col, self.offset
        );
        if let Some(sel) = self.selection {
            s.push_str(&format!(" · {} B selected", sel.len()));
        }
        s
    }

    /// The narrow position: `3:14 · @52 · 12 B sel`.
    pub fn position_short(&self) -> String {
        let mut s = format!("{}:{} · @{}", self.line, self.col, self.offset);
        if let Some(sel) = self.selection {
            s.push_str(&format!(" · {} B sel", sel.len()));
        }
        s
    }

    /// The narrowest position, with a selection only: `3:14 · 12 B sel`.
    fn position_sel(&self) -> Option<String> {
        let sel = self.selection?;
        Some(format!("{}:{} · {} B sel", self.line, self.col, sel.len()))
    }

    /// Just the caret, no byte counts: `3:14` (`3:14 · 12 B sel` with a
    /// selection). Dropped to before a caveat is cut (QA-196).
    fn position_min(&self) -> String {
        self.position_sel()
            .unwrap_or_else(|| format!("{}:{}", self.line, self.col))
    }

    /// The detection label, led by `read-only ·` when applicable.
    pub fn encoding(&self) -> String {
        if self.read_only {
            format!("read-only · {}", self.detection)
        } else {
            self.detection.clone()
        }
    }

    /// The status fitted to `width` cells as one styled line: position
    /// (`text_muted`) on the left, the caveat (`warn`) after it, detection
    /// (`text_muted`; `LF`/`mixed` in `warn`) on the right, at least three
    /// cells apart. Narrowing order (UX spec §6): drop `CRLF`, shorten the
    /// position, drop the charset, then the kind, then `read-only`, then —
    /// when a caveat is present — drop the position's byte counts to the
    /// bare caret (QA-196), then truncate the caveat with `…` (never below
    /// 12 cells) and drop it, and last (with a selection) drop the offset.
    /// Parts are dropped whole; the position is never dropped.
    pub fn line(&self, width: u16, theme: &Theme) -> Line<'static> {
        let width = usize::from(width);
        let muted = Style::default().fg(theme.text_muted);
        let warn = Style::default().fg(theme.warn);
        let fitted = self.fit(width, true);
        let mut spans = Vec::with_capacity(8);
        let mut used = cells(&fitted.left);
        if let Some(m) = &fitted.mode {
            spans.push(TextSpan::styled(m.text.clone(), mode_style(m, theme)));
            spans.push(TextSpan::raw(" ".repeat(GAP)));
            used += cells(&m.text) + GAP;
        }
        spans.push(TextSpan::styled(fitted.left.clone(), muted));
        if let Some(c) = &fitted.caveat {
            spans.push(TextSpan::raw(" ".repeat(GAP)));
            spans.push(TextSpan::styled(c.clone(), warn));
            used += GAP + cells(c);
        }
        let right_w = right_width(&fitted.right);
        if right_w > 0 {
            let pad = width.saturating_sub(used + right_w).max(GAP);
            spans.push(TextSpan::raw(" ".repeat(pad)));
            for (i, (text, is_warn)) in fitted.right.iter().enumerate() {
                if i > 0 {
                    spans.push(TextSpan::styled(" · ", muted));
                }
                spans.push(TextSpan::styled(
                    text.clone(),
                    if *is_warn { warn } else { muted },
                ));
            }
        }
        Line::from(spans)
    }

    /// The bare caret, `3:14` (`3:14 · 12 B sel` with a selection): the
    /// narrowest status a host shows (the lens shell's status line, L9).
    pub fn caret(&self) -> String {
        self.position_min()
    }

    /// The least the status says: [`caret`](Self::caret), or vim's mode chip
    /// and the bare position (a selection shows in the text).
    pub fn mode_and_caret(&self, theme: &Theme) -> Line<'static> {
        let muted = Style::default().fg(theme.text_muted);
        match &self.mode {
            Some(m) if m.modal => Line::from(vec![
                TextSpan::styled(m.text.clone(), mode_style(m, theme)),
                TextSpan::raw(" ".repeat(GAP)),
                TextSpan::styled(self.line_col(), muted),
            ]),
            _ => Line::styled(self.caret(), muted),
        }
    }

    /// Vim's mode chip alone.
    pub fn vim_chip(&self, theme: &Theme) -> Option<Line<'static>> {
        let m = self.mode.as_ref().filter(|m| m.modal)?;
        Some(Line::styled(m.text.clone(), mode_style(m, theme)))
    }

    fn line_col(&self) -> String {
        format!("{}:{}", self.line, self.col)
    }

    /// Cells the whole status takes unshortened, segments three cells apart
    /// (what [`Self::line`] draws when given at least that much room).
    pub fn natural_width(&self) -> u16 {
        u16::try_from(self.fit(usize::MAX, true).width()).unwrap_or(u16::MAX)
    }

    /// The segments that fit in `width` cells. `skip_empty` (the lens
    /// shell's status line) leaves out an empty part instead of drawing its
    /// ` · ` alone (QA-2103: Transmuter's plain bytes have no kind and no
    /// line endings); the classic borders keep their layout.
    fn fit(&self, width: usize, skip_empty: bool) -> Fitted {
        let mut right: Vec<(String, bool)> = Vec::with_capacity(4);
        if self.read_only {
            right.push(("read-only".into(), false));
        }
        let kind_at = (!skip_empty || !self.kind.is_empty()).then(|| {
            right.push((self.kind.clone(), false));
            right.len() - 1
        });
        let charset_at = self.charset.as_ref().map(|c| {
            right.push((c.clone(), false));
            right.len() - 1
        });
        let endings = !skip_empty || !self.line_endings.is_empty();
        if endings {
            right.push((self.line_endings.to_owned(), self.line_endings_warn));
        }
        let mut f = Fitted {
            mode: self.mode.clone(),
            left: self.position(),
            caveat: self.hint.clone(),
            right,
        };
        let fits = |f: &Fitted| f.width() <= width;
        if fits(&f) {
            return f;
        }
        // 1. Drop CRLF (a warned ending stays).
        if endings && !self.line_endings_warn {
            f.right.pop();
            if fits(&f) {
                return f;
            }
        }
        // 2. Shorten the position.
        f.left = self.position_short();
        if fits(&f) {
            return f;
        }
        // 3. Drop the charset, then the kind.
        if let Some(i) = charset_at {
            f.right.remove(i);
            if fits(&f) {
                return f;
            }
        }
        if let Some(i) = kind_at {
            f.right.remove(i);
        }
        if fits(&f) {
            return f;
        }
        // 4. Drop `read-only` (a refused edit still says why in a toast;
        //    UX E6 request 3: whole parts go, nothing is cut mid-word).
        if self.read_only {
            f.right.remove(0);
            if fits(&f) {
                return f;
            }
        }
        // 4b. QA-196: when a caveat is present (e.g. the Recast length
        //     warning `! Content-Length … · M-K fixes`), drop the position's
        //     byte counts down to the caret before cutting the caveat, so
        //     its fix key survives instead of being truncated away.
        if f.caveat.is_some() {
            f.left = self.position_min();
            if fits(&f) {
                return f;
            }
        }
        // 5. Truncate the caveat, keeping at least MIN_CAVEAT cells, or
        //    drop it.
        if let Some(c) = f.caveat.take() {
            let rest = Fitted {
                caveat: None,
                ..f.clone()
            };
            let room = width.saturating_sub(rest.width() + GAP);
            if room >= MIN_CAVEAT {
                f.caveat = Some(truncate(&c, room));
            }
            if fits(&f) {
                return f;
            }
        }
        // 6. With a selection, drop the offset: `2:13 · 20 B sel`.
        if let Some(short) = self.position_sel() {
            f.left = short;
        }
        // 6b. The mode is the last to go: the position gives up its byte
        //     counts for it first, and for vim's the selection's size too.
        if f.mode.is_some() && !fits(&f) {
            let left = std::mem::replace(&mut f.left, self.position_min());
            if !fits(&f) && f.mode.as_ref().is_some_and(|m| m.modal) {
                f.left = self.line_col();
            }
            if !fits(&f) {
                f.mode = None;
                f.left = left;
            }
        }
        // 7. The position stays even if it alone overflows (cut by the
        //    buffer).
        f
    }
}

/// Segments chosen by [`EditorStatus::fit`].
#[derive(Debug, Clone)]
struct Fitted {
    mode: Option<ModeChip>,
    left: String,
    caveat: Option<String>,
    right: Vec<(String, bool)>,
}

impl Fitted {
    fn width(&self) -> usize {
        let mut w = cells(&self.left);
        if let Some(m) = &self.mode {
            w += cells(&m.text) + GAP;
        }
        if let Some(c) = &self.caveat {
            w += GAP + cells(c);
        }
        let r = right_width(&self.right);
        if r > 0 {
            w += GAP + r;
        }
        w
    }
}

/// The mode chip's style: the accent is for Normal only, where a key is a
/// command.
pub fn mode_style(m: &ModeChip, theme: &Theme) -> Style {
    if m.armed {
        Style::default().fg(theme.accent)
    } else {
        Style::default().fg(theme.text_muted)
    }
}

fn cells(s: &str) -> usize {
    TextSpan::raw(s).width()
}

fn right_width(parts: &[(String, bool)]) -> usize {
    let sep = 3 * parts.len().saturating_sub(1);
    parts.iter().map(|(p, _)| cells(p)).sum::<usize>() + sep
}

/// `s` cut to at most `room` cells, ending in `…` if cut.
fn truncate(s: &str, room: usize) -> String {
    if cells(s) <= room {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = cells(c.encode_utf8(&mut [0u8; 4]));
        if w + cw + 1 > room {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// Why the view differs from a plain read of the body (UX spec §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Caveat {
    /// A binary body in the read-only hex view.
    Binary,
    /// A content-encoded body in the hex view; the codings, `+`-joined.
    Encoded(String),
    /// A chunked body, framing shown as-is.
    Chunked,
    /// Too large to tokenize (limit in bytes).
    TooLarge(usize),
    /// UTF-16/32 text.
    WideCharset,
    /// Content-Type disagrees with the sniffed kind.
    Mismatch(String),
}

impl Caveat {
    /// The caveat text. In a read-only editor `read-only` is already in the
    /// detection segment, so the binary caveat does not repeat it.
    pub fn text(&self, read_only: bool) -> String {
        match self {
            Caveat::Binary if read_only => "Binary body · hex view".into(),
            Caveat::Binary => "Binary body · read-only hex view".into(),
            Caveat::Encoded(c) => format!("{c} body · hex view, not decompressed"),
            Caveat::Chunked => "Chunked body · framing shown as-is".into(),
            Caveat::TooLarge(limit) => format!("Body over {} · not highlighted", size(*limit)),
            Caveat::WideCharset => "UTF-16/32 body · not highlighted".into(),
            Caveat::Mismatch(s) => s.clone(),
        }
    }
}

/// `1 MiB`, `1.5 MiB`, `256 KiB`, `100 B`.
fn size(n: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    if n >= MIB {
        if n.is_multiple_of(MIB) {
            format!("{} MiB", n / MIB)
        } else {
            format!("{:.1} MiB", n as f64 / MIB as f64)
        }
    } else if n >= KIB {
        format!("{} KiB", n / KIB)
    } else {
        format!("{n} B")
    }
}

/// The detection segment's parts for one generation of the message
/// (computed with the highlight, never per keystroke).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct DetectionLabel {
    /// Body kind with codings.
    pub kind: String,
    /// Charset, if one applies.
    pub charset: Option<String>,
    /// Head line endings.
    pub eol: &'static str,
    /// The line endings are not CRLF.
    pub eol_warn: bool,
}

impl DetectionLabel {
    /// `JSON · utf-8 · CRLF`.
    pub fn joined(&self) -> String {
        let mut parts: Vec<&str> = vec![&self.kind];
        if let Some(c) = &self.charset {
            parts.push(c);
        }
        parts.push(self.eol);
        parts.join(" · ")
    }
}

/// The pretty view's word: that it is a view, or why the bytes are shown
/// as they are. A body that is no document at all says nothing (the view
/// stays on from one message to the next).
fn pretty_hint(ed: &Editor) -> Option<String> {
    match &ed.pretty {
        Pretty::Shown(_) => {
            Some("Pretty view · line breaks and indents are not in the bytes".into())
        }
        Pretty::Missed(PrettyMiss::OtherKind) | Pretty::Off => None,
        Pretty::Missed(m) => Some(m.text()),
    }
}

pub(super) fn status(ed: &Editor) -> EditorStatus {
    let buf = ed.msg.as_bytes();
    let lay = ed.layout();
    // Under a block the caret is the glyph it covers.
    let at = ed.block_at().unwrap_or(ed.cursor);
    let line = lay.line_of(at);
    let col = lay.col_of(at);
    let d = &ed.detection;
    EditorStatus {
        mode: ed.mode_chip(),
        line: line + 1,
        col: col + 1,
        offset: at,
        len: buf.len(),
        selection: ed.selection(),
        detection: d.joined(),
        hint: pretty_hint(ed)
            .or_else(|| ed.body.caveat.as_ref().map(|c| c.text(ed.opts.read_only))),
        read_only: ed.opts.read_only,
        kind: d.kind.clone(),
        charset: d.charset.clone(),
        line_endings: d.eol,
        line_endings_warn: d.eol_warn,
    }
}

/// `s` with every character that must not reach a terminal raw (controls,
/// C1, bidi and zero-width formatting, combining marks) replaced by the
/// escape the editor draws for it: `\xNN` for ASCII controls, `\u{…}`
/// otherwise. Status text quotes header values (charset, content codings),
/// which are attacker-controlled.
pub(super) fn display_safe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !is_hidden_char(c) {
            out.push(c);
        } else if c.is_ascii() {
            out.push_str(&format!("\\x{:02x}", u32::from(c)));
        } else {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        }
    }
    out
}

/// Short name of a content coding.
pub(super) fn coding_name(c: &ContentCoding) -> &str {
    match c {
        ContentCoding::Gzip => "gzip",
        ContentCoding::Deflate => "deflate",
        ContentCoding::Brotli => "br",
        ContentCoding::Zstd => "zstd",
        ContentCoding::Compress => "compress",
        ContentCoding::Other(s) => s,
    }
}

/// Display name of a body kind.
pub(super) fn kind_name(k: &BodyKind) -> &'static str {
    match k {
        BodyKind::Empty => "No body",
        BodyKind::Json => "JSON",
        BodyKind::Html => "HTML",
        BodyKind::Xml => "XML",
        BodyKind::FormUrlEncoded => "Form",
        BodyKind::Multipart { .. } => "Multipart",
        BodyKind::JavaScript => "JavaScript",
        BodyKind::Css => "CSS",
        BodyKind::PlainText => "Text",
        BodyKind::Binary(BinaryKind::Image) => "Binary (image)",
        BodyKind::Binary(BinaryKind::Font) => "Binary (font)",
        BodyKind::Binary(BinaryKind::Media) => "Binary (media)",
        BodyKind::Binary(_) => "Binary",
    }
}

/// "Content-Type says X, body looks like Y" for a detection mismatch.
pub(super) fn mismatch_hint(det: &Detection) -> Option<String> {
    let declared = det.declared.as_ref()?;
    let sniffed = det.sniffed.as_ref()?;
    Some(format!(
        "Content-Type says {}, body looks like {}",
        kind_name(declared),
        kind_name(sniffed)
    ))
}

/// The text encoding: declared charset, BOM, else sniffed from the body.
/// Lower-case, except `non-UTF-8` for bytes that are not UTF-8.
fn charset(msg: &HttpMessage, det: &Detection) -> Option<String> {
    if let Some(c) = &det.charset {
        return Some(display_safe(&c.to_lowercase()));
    }
    if let Some(b) = det.bom {
        return Some(
            match b {
                Bom::Utf8 => "utf-8 bom",
                Bom::Utf16Le => "utf-16le",
                Bom::Utf16Be => "utf-16be",
                Bom::Utf32Le => "utf-32le",
                Bom::Utf32Be => "utf-32be",
            }
            .into(),
        );
    }
    let body = msg.body();
    if body.is_empty() || matches!(det.kind, BodyKind::Binary(_)) || det.is_encoded() {
        return None;
    }
    let head = body.get(..CHARSET_SNIFF.min(body.len())).unwrap_or(body);
    let valid = match std::str::from_utf8(head) {
        Ok(_) => true,
        // A character cut by the sniff limit is still UTF-8.
        Err(e) => e.error_len().is_none() && head.len() < body.len(),
    };
    Some(
        if !valid {
            "non-UTF-8"
        } else if head.is_ascii() {
            "ascii"
        } else {
            "utf-8"
        }
        .into(),
    )
}

/// The detection parts: body kind (with encodings), charset, head line
/// endings. Header-derived text is made terminal-safe.
pub(super) fn detection_label(msg: &HttpMessage) -> DetectionLabel {
    let det = msg.body_detection();
    let mut kind = kind_name(&det.kind).to_owned();
    if det.is_encoded() {
        let codings: Vec<&str> = det.content_encoding.iter().map(coding_name).collect();
        kind.push_str(&format!(" ({})", codings.join("+")));
    }
    if det.chunked {
        kind.push_str(" (chunked)");
    }
    let (eol, eol_warn) = match msg.parsed().line_ending_style {
        LineEndingStyle::Crlf => ("CRLF", false),
        LineEndingStyle::Lf => ("LF", true),
        LineEndingStyle::Mixed => ("mixed CRLF/LF", true),
        LineEndingStyle::None => ("no line ending", false),
    };
    DetectionLabel {
        kind: display_safe(&kind),
        charset: charset(msg, det),
        eol,
        eol_warn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(raw: &[u8]) -> String {
        detection_label(&HttpMessage::detect(raw.to_vec())).joined()
    }

    #[test]
    fn labels() {
        assert_eq!(
            label(
                &b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"\xc3\xa9\"}"[..]
            ),
            "JSON · utf-8 · CRLF"
        );
        assert_eq!(label(b"GET / HTTP/1.1\nHost: a\n\n"), "No body · LF");
        assert_eq!(
            label(&b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Type: text/html; charset=UTF-8\r\n\r\n\x1f\x8b\x08"[..]),
            "HTML (gzip) · utf-8 · CRLF"
        );
        let l = label(b"POST / HTTP/1.1\r\n\r\nab\xff");
        assert!(l.contains("non-UTF-8") || l.contains("Binary"), "{l}");
        assert!(!l.contains("bytes"));
        let d = detection_label(&HttpMessage::detect(&b"GET / HTTP/1.1\nA: b\r\n\r\n"[..]));
        assert_eq!((d.eol, d.eol_warn), ("mixed CRLF/LF", true));
    }

    #[test]
    fn caveat_copy() {
        assert_eq!(
            Caveat::Encoded("gzip+br".into()).text(false),
            "gzip+br body · hex view, not decompressed"
        );
        assert_eq!(
            Caveat::Binary.text(false),
            "Binary body · read-only hex view"
        );
        assert_eq!(Caveat::Binary.text(true), "Binary body · hex view");
        assert_eq!(
            Caveat::TooLarge(1024 * 1024).text(false),
            "Body over 1 MiB · not highlighted"
        );
        assert_eq!(
            Caveat::TooLarge(512 * 1024).text(false),
            "Body over 512 KiB · not highlighted"
        );
        assert_eq!(size(3 * 1024 * 1024 / 2), "1.5 MiB");
        for c in [
            Caveat::Binary,
            Caveat::Encoded("gzip".into()),
            Caveat::Chunked,
            Caveat::TooLarge(2 << 20),
            Caveat::WideCharset,
        ] {
            assert!(cells(&c.text(false)) <= 40, "{c:?}");
        }
    }

    fn st(read_only: bool, eol: &'static str, hint: Option<&str>) -> EditorStatus {
        EditorStatus {
            mode: None,
            line: 7,
            col: 12,
            offset: 52,
            len: 168,
            selection: Some(Span::new(10, 30)),
            detection: String::new(),
            hint: hint.map(str::to_owned),
            read_only,
            kind: "JSON".into(),
            charset: Some("utf-8".into()),
            line_endings: eol,
            line_endings_warn: eol != "CRLF",
        }
    }

    fn text(s: &EditorStatus, w: u16) -> String {
        let line = s.line(w, &Theme::dark());
        let t: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            cells(t.trim_end()) <= usize::from(w).max(cells(&s.position_short())),
            "{t:?}"
        );
        t.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// QA-2103: a plain-bytes buffer (Transmuter: no kind, no line endings)
    /// draws no empty part, so no stray `·`, at any width.
    #[test]
    fn empty_parts_are_not_drawn() {
        let mut s = st(false, "", None);
        s.kind = String::new();
        s.charset = None;
        s.selection = None;
        let lens = Theme::dark().with_shell(crate::shell::Shell::Lens);
        let shown = |s: &EditorStatus, w: u16| -> String {
            let line = s.line(w, &lens);
            let t: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            t.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        for w in [80, 30, 12] {
            assert!(!shown(&s, w).ends_with('·'), "{w}: {}", shown(&s, w));
        }
        assert!(!shown(&s, 80).contains("B ·"), "{}", shown(&s, 80));
        s.charset = Some("utf-8".into());
        assert!(shown(&s, 80).ends_with("utf-8"), "{}", shown(&s, 80));
    }

    /// E6 (UX interaction §12 request 3): a selection on a read-only
    /// editor at the Proxy 80×24 response border (34 cells) drops whole
    /// parts, never `read-` cut mid-word.
    #[test]
    fn a_read_only_selection_drops_whole_parts_at_the_proxy_border() {
        let s = EditorStatus {
            mode: None,
            line: 2,
            col: 13,
            offset: 29,
            len: 101,
            selection: Some(Span::new(9, 29)),
            detection: String::new(),
            hint: None,
            read_only: true,
            kind: "HTML".into(),
            charset: Some("utf-8".into()),
            line_endings: "CRLF",
            line_endings_warn: false,
        };
        assert_eq!(text(&s, 34), "2:13 · @29 · 20 B sel read-only");
        assert_eq!(text(&s, 25), "2:13 · @29 · 20 B sel");
        assert_eq!(text(&s, 18), "2:13 · 20 B sel");
        // Without a selection the offset stays.
        let caret = EditorStatus {
            mode: None,
            selection: None,
            ..s
        };
        assert_eq!(text(&caret, 34), "2:13 · @29 read-only · HTML");
        assert_eq!(text(&caret, 27), "2:13 · @29 read-only");
        assert_eq!(text(&caret, 20), "2:13 · @29");
        // Nothing is ever cut mid-part.
        for w in 0..60 {
            let t = text(&caret, w);
            assert!(!t.contains("read-") || t.contains("read-only"), "{w}: {t}");
        }
    }

    #[test]
    fn narrowing_order() {
        let s = st(false, "CRLF", Some("Chunked body · framing shown as-is"));
        let full = "Ln 7, Col 12 · offset 52 · 20 B selected Chunked body · framing shown as-is JSON · utf-8 · CRLF";
        assert_eq!(text(&s, 120), full);
        // 1. CRLF goes first.
        assert_eq!(
            text(&s, 92),
            "Ln 7, Col 12 · offset 52 · 20 B selected Chunked body · framing shown as-is JSON · utf-8"
        );
        // 2. Then the position shortens.
        assert_eq!(
            text(&s, 80),
            "7:12 · @52 · 20 B sel Chunked body · framing shown as-is JSON · utf-8"
        );
        // 3. Then the charset and the kind.
        assert_eq!(
            text(&s, 70),
            "7:12 · @52 · 20 B sel Chunked body · framing shown as-is JSON"
        );
        assert_eq!(
            text(&s, 64),
            "7:12 · @52 · 20 B sel Chunked body · framing shown as-is"
        );
        // 4b. QA-196: the position's byte counts (`@52`) go before the
        //     caveat is cut, so more of the caveat survives at narrow
        //     widths (the Recast `… · M-K fixes` key is kept this way).
        assert_eq!(
            text(&s, 50),
            "7:12 · 20 B sel Chunked body · framing shown as…"
        );
        assert_eq!(text(&s, 41), "7:12 · 20 B sel Chunked body · framing…");
        assert_eq!(text(&s, 38), "7:12 · 20 B sel Chunked body · fram…");
        // 5/6. The caveat is finally dropped; the position stays, without
        //      the offset when even that does not fit (UX E6 request 3).
        assert_eq!(text(&s, 25), "7:12 · 20 B sel");
        assert_eq!(text(&s, 10), "7:12 · 20 B sel");
    }

    /// QA-196: in a narrow Recast border with long byte counts, the length
    /// caveat's fix key (`M-K`) is kept — the position drops its byte counts
    /// to `line:col` before the caveat is cut.
    #[test]
    fn a_long_byte_count_shortens_the_position_before_cutting_the_caveat_key() {
        let s = EditorStatus {
            mode: None,
            line: 3,
            col: 14,
            offset: 1_048_576,
            len: 2_097_152,
            selection: None,
            detection: String::new(),
            hint: Some("! Length 1048576≠2097152 · M-K".into()),
            read_only: false,
            kind: "JSON".into(),
            charset: Some("utf-8".into()),
            line_endings: "CRLF",
            line_endings_warn: false,
        };
        // The position shrinks to the bare caret, keeping the key.
        let t = text(&s, 42);
        assert!(t.contains("M-K"), "the fix key was cut: {t:?}");
        assert!(t.starts_with("3:14 !"), "byte counts not dropped: {t:?}");
    }

    #[test]
    fn warned_endings_stay_and_read_only_goes_whole() {
        let s = st(true, "LF", Some("Binary body · hex view"));
        assert_eq!(
            text(&s, 120),
            "Ln 7, Col 12 · offset 52 · 20 B selected Binary body · hex view read-only · JSON · utf-8 · LF"
        );
        // After the kind: read-only, then the caveat, then the offset.
        assert_eq!(
            text(&s, 57),
            "7:12 · @52 · 20 B sel Binary body · hex view LF"
        );
        // QA-196: the byte counts drop before the caveat, so the whole
        // `Binary body · hex view` survives narrower than before.
        assert_eq!(text(&s, 46), "7:12 · 20 B sel Binary body · hex view LF");
        assert_eq!(text(&s, 44), "7:12 · 20 B sel Binary body · hex vi… LF");
        assert_eq!(text(&s, 20), "7:12 · 20 B sel LF");
        assert_eq!(s.encoding().matches("read-only").count(), 1);
        // LF is drawn in warn, the rest of the detection in text_muted.
        let theme = Theme::dark();
        let line = s.line(120, &theme);
        let lf = line.spans.iter().find(|sp| sp.content == "LF").unwrap();
        assert_eq!(lf.style.fg, Some(theme.warn));
        let ro = line
            .spans
            .iter()
            .find(|sp| sp.content == "read-only")
            .unwrap();
        assert_eq!(ro.style.fg, Some(theme.text_muted));
    }
}
