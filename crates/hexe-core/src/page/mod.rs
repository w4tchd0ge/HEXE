//! HEXE's own pages (playtest D1/D2): the one builder behind every HTML
//! page HEXE serves to a browser — the proxy's error pages, the managed
//! browser's refusal, landing and "no search engine" pages.
//!
//! A [`Page`] is plain data: a title, the cause in a sentence, a "What you
//! can do" block, notes and a "Technical details" block. [`Page::html`]
//! draws it as one self-contained document (inline CSS only; no script,
//! image, font or other external resource, so it loads under
//! `default-src 'none'; style-src 'unsafe-inline'`) in the colours of a
//! [`PageStyle`]; [`Page::plain`] gives the same parts as short text lines.
//! **Every dynamic value is HTML-escaped at draw time** ([`escape_html`]):
//! callers hand over raw text (a host name, a server's error string) and
//! cannot inject markup.
//!
//! The colours are plain RGB triples: this crate knows nothing about the
//! terminal. The front end fills a [`SharedPageStyle`] from its theme and
//! sets it again when the theme reloads; the proxy listener and the managed
//! browser's listener read the same handle each time they answer.
//!
//! **Which body a request gets** ([`wants_html`]): the HTML page only for a
//! request a person is looking at —
//!
//! 1. never for `CONNECT`;
//! 2. if the request carries `Sec-Fetch-Mode` or `Sec-Fetch-Dest`: only for
//!    `Sec-Fetch-Mode: navigate` or `Sec-Fetch-Dest: document`;
//! 3. otherwise (plain-HTTP sites get no `Sec-Fetch-*`, old browsers): only
//!    if `Accept` lists `text/html` itself (`*/*` does not count).
//!
//! Everything else (sub-resources, `fetch`, curl, tools run through the
//! proxy, a failure before any request was read) keeps a short
//! `text/plain` body.

use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

use crate::http::HttpMessage;

#[cfg(test)]
mod tests;

/// The content security policy of every page: nothing loads but the inline
/// style sheet.
pub const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// One sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Rgb {
    /// Rough perceived lightness, 0–255 (which `color-scheme` the page
    /// names, so scroll bars match).
    fn lightness(self) -> u32 {
        (u32::from(self.0) * 299 + u32::from(self.1) * 587 + u32::from(self.2) * 114) / 1000
    }
}

/// The colours of a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageStyle {
    /// The window behind the card.
    pub background: Rgb,
    /// The card.
    pub surface: Rgb,
    /// Body text.
    pub text: Rgb,
    /// Secondary text: the brand line, notes, technical details.
    pub muted: Rgb,
    /// The instruction block's heading, settings paths, the brand.
    pub accent: Rgb,
    /// The title of a refusal.
    pub warn: Rgb,
    /// The title of a failure.
    pub danger: Rgb,
    /// The card's frame and the rules between blocks.
    pub border: Rgb,
}

impl PageStyle {
    /// The built-in dark look (HEXE's own dark palette), used until a front
    /// end sets one and for themes that carry no colours.
    pub const DARK: Self = Self {
        background: Rgb(0x16, 0x18, 0x1d),
        surface: Rgb(0x1d, 0x20, 0x27),
        text: Rgb(0xd8, 0xdc, 0xe3),
        muted: Rgb(0x8f, 0x96, 0xa3),
        accent: Rgb(0xff, 0x8c, 0x42),
        warn: Rgb(0xe5, 0xb5, 0x67),
        danger: Rgb(0xf0, 0x6c, 0x75),
        border: Rgb(0x4a, 0x50, 0x5c),
    };

    /// The built-in light look.
    pub const LIGHT: Self = Self {
        background: Rgb(0xf4, 0xf5, 0xf7),
        surface: Rgb(0xff, 0xff, 0xff),
        text: Rgb(0x1c, 0x1f, 0x26),
        muted: Rgb(0x5b, 0x64, 0x72),
        accent: Rgb(0xb4, 0x50, 0x0f),
        warn: Rgb(0x8a, 0x5a, 0x00),
        danger: Rgb(0xb3, 0x26, 0x1e),
        border: Rgb(0xc9, 0xce, 0xd6),
    };

    /// The built-in look for a light or dark front end.
    pub const fn fallback(light: bool) -> Self {
        if light {
            Self::LIGHT
        } else {
            Self::DARK
        }
    }
}

impl Default for PageStyle {
    fn default() -> Self {
        Self::DARK
    }
}

/// The page colours shared by every listener: set by the front end (at
/// start and on each theme reload), read per answer. Clones share one
/// value; two handles are equal when they are the same handle.
#[derive(Debug, Clone, Default)]
pub struct SharedPageStyle(Arc<RwLock<PageStyle>>);

impl SharedPageStyle {
    /// A handle holding `style`.
    pub fn new(style: PageStyle) -> Self {
        Self(Arc::new(RwLock::new(style)))
    }

    /// The colours now.
    pub fn get(&self) -> PageStyle {
        *self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the colours for every page served from now on.
    pub fn set(&self, style: PageStyle) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = style;
    }
}

impl PartialEq for SharedPageStyle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SharedPageStyle {}

/// What kind of page it is (the title's colour and the brand line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// One of HEXE's own pages (landing, no search engine).
    Info,
    /// HEXE refused the request.
    Refused,
    /// HEXE tried and failed.
    Failed,
}

impl Tone {
    const fn kicker(self) -> &'static str {
        match self {
            Self::Info => "this page is from HEXE",
            Self::Refused => "nothing was sent to the site",
            Self::Failed => "this page is from HEXE, not from the site",
        }
    }
}

/// A piece of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Strong(String),
    Code(String),
}

/// One line of a page: text with emphasised and literal pieces. Built from
/// raw values; escaping happens when the page is drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line(Vec<Piece>);

impl Line {
    /// An empty line.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds plain text.
    #[must_use]
    pub fn text(mut self, s: impl Into<String>) -> Self {
        self.0.push(Piece::Text(s.into()));
        self
    }

    /// Adds an emphasised value (a host, a project name).
    #[must_use]
    pub fn strong(mut self, s: impl Into<String>) -> Self {
        self.0.push(Piece::Strong(s.into()));
        self
    }

    /// Adds a literal (a settings path, an address).
    #[must_use]
    pub fn code(mut self, s: impl Into<String>) -> Self {
        self.0.push(Piece::Code(s.into()));
        self
    }

    fn html(&self, out: &mut String) {
        for piece in &self.0 {
            let (open, s, close) = match piece {
                Piece::Text(s) => ("", s, ""),
                Piece::Strong(s) => ("<strong>", s, "</strong>"),
                Piece::Code(s) => ("<code>", s, "</code>"),
            };
            out.push_str(open);
            out.push_str(&escape_html(s));
            out.push_str(close);
        }
    }

    fn plain(&self, out: &mut String) {
        for piece in &self.0 {
            let (Piece::Text(s) | Piece::Strong(s) | Piece::Code(s)) = piece;
            out.extend(s.chars().map(|c| if c.is_control() { '?' } else { c }));
        }
    }
}

impl From<&str> for Line {
    fn from(s: &str) -> Self {
        Self::new().text(s)
    }
}

impl From<String> for Line {
    fn from(s: String) -> Self {
        Self::new().text(s)
    }
}

/// A page, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// What kind of page.
    pub tone: Tone,
    /// What happened, in a few words (the heading and the window title).
    pub title: String,
    /// The cause, one sentence per line.
    pub lead: Vec<Line>,
    /// The "What you can do" block, one option per line (none: no block).
    pub actions: Vec<Line>,
    /// Remarks after the instructions, drawn secondary.
    pub notes: Vec<Line>,
    /// The "Technical details" block: raw text, drawn secondary.
    pub details: Option<String>,
}

/// The heading of the instruction block.
pub const ACTIONS_HEADING: &str = "What you can do";
/// The heading of the raw-text block.
pub const DETAILS_HEADING: &str = "Technical details";

impl Page {
    /// A page with a title and nothing else.
    pub fn new(tone: Tone, title: impl Into<String>) -> Self {
        Self {
            tone,
            title: title.into(),
            lead: Vec::new(),
            actions: Vec::new(),
            notes: Vec::new(),
            details: None,
        }
    }

    /// Adds a sentence of cause.
    #[must_use]
    pub fn lead(mut self, line: impl Into<Line>) -> Self {
        self.lead.push(line.into());
        self
    }

    /// Adds an option to "What you can do".
    #[must_use]
    pub fn action(mut self, line: impl Into<Line>) -> Self {
        self.actions.push(line.into());
        self
    }

    /// Adds a remark.
    #[must_use]
    pub fn note(mut self, line: impl Into<Line>) -> Self {
        self.notes.push(line.into());
        self
    }

    /// Sets the technical details.
    #[must_use]
    pub fn details(mut self, raw: impl Into<String>) -> Self {
        self.details = Some(raw.into());
        self
    }

    /// The whole HTML document in `style`'s colours.
    pub fn html(&self, style: &PageStyle) -> String {
        let title = escape_html(&self.title);
        let mut out = String::with_capacity(4096);
        out.push_str(
            "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>",
        );
        out.push_str(&title);
        out.push_str(" · HEXE</title>\n<style>\n");
        out.push_str(&css(style, self.tone));
        out.push_str("</style>\n</head>\n<body>\n<main>\n<p class=\"brand\"><b>HEXE</b> · ");
        out.push_str(self.tone.kicker());
        out.push_str("</p>\n<h1>");
        out.push_str(&title);
        out.push_str("</h1>\n");
        for line in &self.lead {
            out.push_str("<p>");
            line.html(&mut out);
            out.push_str("</p>\n");
        }
        if !self.actions.is_empty() {
            out.push_str("<section class=\"do\">\n<h2>");
            out.push_str(ACTIONS_HEADING);
            out.push_str("</h2>\n<ul>\n");
            for line in &self.actions {
                out.push_str("<li>");
                line.html(&mut out);
                out.push_str("</li>\n");
            }
            out.push_str("</ul>\n</section>\n");
        }
        if !self.notes.is_empty() {
            out.push_str("<section class=\"notes\">\n");
            for line in &self.notes {
                out.push_str("<p>");
                line.html(&mut out);
                out.push_str("</p>\n");
            }
            out.push_str("</section>\n");
        }
        if let Some(raw) = &self.details {
            out.push_str("<section class=\"details\">\n<h2>");
            out.push_str(DETAILS_HEADING);
            out.push_str("</h2>\n<pre>");
            out.push_str(&escape(raw, true));
            out.push_str("</pre>\n</section>\n");
        }
        out.push_str("</main>\n</body>\n</html>\n");
        out
    }

    /// The same parts as text, each on its own line: `hexe: <title>`, the
    /// cause, `What you can do: …`, the notes, `Technical details: …`.
    pub fn plain(&self) -> String {
        fn joined(lines: &[Line], out: &mut String) {
            for (i, line) in lines.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                line.plain(out);
            }
            out.push('\n');
        }
        let mut out = String::from("hexe: ");
        joined(&[Line::from(self.title.as_str())], &mut out);
        if !self.lead.is_empty() {
            joined(&self.lead, &mut out);
        }
        if !self.actions.is_empty() {
            out.push_str(ACTIONS_HEADING);
            out.push_str(": ");
            joined(&self.actions, &mut out);
        }
        if !self.notes.is_empty() {
            joined(&self.notes, &mut out);
        }
        if let Some(raw) = &self.details {
            out.push_str(DETAILS_HEADING);
            out.push_str(": ");
            joined(&[Line::from(raw.replace('\n', " · "))], &mut out);
        }
        out
    }

    /// The page as a complete `HTTP/1.1` response: the HTML document when
    /// `html`, else [`Self::plain`]. `status` is the code and reason
    /// (`403 Forbidden`); `extra` is further header lines, each ending in
    /// CRLF, written by the caller from fixed text.
    pub fn response(
        &self,
        status: &str,
        extra: &str,
        html: bool,
        style: &PageStyle,
    ) -> HttpMessage {
        if html {
            respond(status, HTML_TYPE, extra, &self.html(style))
        } else {
            respond(status, PLAIN_TYPE, extra, &self.plain())
        }
    }
}

/// `Content-Type` of the HTML page.
pub const HTML_TYPE: &str = "text/html; charset=utf-8";
/// `Content-Type` of the short text body.
pub const PLAIN_TYPE: &str = "text/plain; charset=utf-8";

/// A complete `HTTP/1.1` response with a fixed body, never cached or
/// sniffed, under [`CSP`].
pub fn respond(status: &str, ctype: &str, extra: &str, body: &str) -> HttpMessage {
    HttpMessage::response(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
             Content-Security-Policy: {CSP}\r\n{extra}\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

/// The style sheet: a terminal-like card, monospace, one column that wraps
/// on a narrow window.
fn css(s: &PageStyle, tone: Tone) -> String {
    let scheme = if s.background.lightness() > 127 {
        "light"
    } else {
        "dark"
    };
    let title = match tone {
        Tone::Info => s.text,
        Tone::Refused => s.warn,
        Tone::Failed => s.danger,
    };
    let PageStyle {
        background,
        surface,
        text,
        muted,
        accent,
        border,
        ..
    } = *s;
    format!(
        ":root{{color-scheme:{scheme}}}\n\
         *{{box-sizing:border-box}}\n\
         html,body{{margin:0;background:{background};color:{text}}}\n\
         body{{padding:2.5rem 1rem;font:15px/1.55 ui-monospace,\"SF Mono\",\"Cascadia Mono\",\
         \"JetBrains Mono\",Menlo,Consolas,\"DejaVu Sans Mono\",\"Liberation Mono\",monospace}}\n\
         main{{max-width:46rem;margin:0 auto;padding:1.25rem 1.5rem 1.4rem;\
         background:{surface};border:1px solid {border};border-top:3px solid {title}}}\n\
         p,li,h1,pre{{overflow-wrap:anywhere}}\n\
         p{{margin:0 0 .6rem}}\n\
         .brand{{margin:0 0 1rem;color:{muted};font-size:.85em}}\n\
         .brand b{{color:{accent};letter-spacing:.12em}}\n\
         h1{{margin:0 0 .75rem;font-size:1.25em;line-height:1.35;color:{title}}}\n\
         h2{{margin:0 0 .5rem;font-size:.85em;letter-spacing:.06em;text-transform:uppercase}}\n\
         strong{{font-weight:700}}\n\
         code{{font:inherit;color:{accent}}}\n\
         section{{margin-top:1.1rem;padding-top:1rem;border-top:1px solid {border}}}\n\
         .do h2{{color:{accent}}}\n\
         ul{{margin:0;padding-left:1.3rem}}\n\
         li{{margin:0 0 .45rem}}\n\
         li::marker{{color:{accent}}}\n\
         .notes,.details{{color:{muted};font-size:.9em}}\n\
         .notes p:last-child{{margin:0}}\n\
         .details h2{{color:{muted};font-weight:400}}\n\
         pre{{margin:0;font:inherit;white-space:pre-wrap}}\n\
         @media (max-width:32rem){{body{{padding:.6rem}}main{{padding:1rem}}}}\n"
    )
}

/// HTML-escapes `s` (`& < > " '`); control characters become `?`.
pub fn escape_html(s: &str) -> String {
    escape(s, false)
}

fn escape(s: &str, keep_newlines: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' if keep_newlines => out.push('\n'),
            c if c.is_control() => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

/// True if `request` should be answered with the HTML page rather than the
/// short text body (the rule in the module docs).
pub fn wants_html(request: &HttpMessage) -> bool {
    if request
        .method()
        .is_some_and(|m| m.eq_ignore_ascii_case(b"CONNECT"))
    {
        return false;
    }
    let mode = request.header_value("sec-fetch-mode");
    let dest = request.header_value("sec-fetch-dest");
    if mode.is_some() || dest.is_some() {
        let is = |v: Option<&[u8]>, want: &[u8]| {
            v.is_some_and(|v| v.trim_ascii().eq_ignore_ascii_case(want))
        };
        return is(mode, b"navigate") || is(dest, b"document");
    }
    request.header_value("accept").is_some_and(accepts_html)
}

/// True if an `Accept` value lists `text/html` itself with a non-zero
/// weight.
fn accepts_html(accept: &[u8]) -> bool {
    accept.split(|&b| b == b',').any(|range| {
        let mut parts = range.split(|&b| b == b';');
        let media = parts.next().unwrap_or_default().trim_ascii();
        media.eq_ignore_ascii_case(b"text/html")
            && !parts.any(|p| {
                let p: Vec<u8> = p
                    .iter()
                    .filter(|b| !b.is_ascii_whitespace())
                    .map(u8::to_ascii_lowercase)
                    .collect();
                p.strip_prefix(b"q=")
                    .is_some_and(|q| !q.is_empty() && q.iter().all(|b| matches!(b, b'0' | b'.')))
            })
    })
}
