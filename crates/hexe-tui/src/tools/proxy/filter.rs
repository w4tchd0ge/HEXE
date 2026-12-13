//! The history filter (text plus quick toggles) and the single-line text
//! input used by the filter bar and the comment field.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use hexe_core::history::{HideClass, HideSet, HistoryQuery, HistorySummary, MimeKind, ToolSource};

use super::actions::{FilterToggle, StatusClass};

/// Kinds hidden by "hide static assets".
const STATIC: [MimeKind; 5] = [
    MimeKind::Image,
    MimeKind::Font,
    MimeKind::Css,
    MimeKind::Script,
    MimeKind::Media,
];

/// The MIME quick filter, cycled by `history.filter.mime_next`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MimePreset {
    /// Any MIME kind.
    #[default]
    All,
    /// HTML.
    Html,
    /// JSON.
    Json,
    /// JavaScript.
    Script,
    /// XML.
    Xml,
    /// CSS.
    Css,
    /// Unstructured text.
    Text,
    /// Images.
    Image,
    /// Fonts, media and other binary content.
    Binary,
}

impl MimePreset {
    const CYCLE: [MimePreset; 9] = [
        Self::All,
        Self::Html,
        Self::Json,
        Self::Script,
        Self::Xml,
        Self::Css,
        Self::Text,
        Self::Image,
        Self::Binary,
    ];

    /// The next preset, wrapping to `All`.
    pub fn next(self) -> Self {
        let i = Self::CYCLE.iter().position(|p| *p == self).unwrap_or(0);
        Self::CYCLE.get(i + 1).copied().unwrap_or(MimePreset::All)
    }

    /// Chip label (`all`, `html`, …).
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Html => "html",
            Self::Json => "json",
            Self::Script => "script",
            Self::Xml => "xml",
            Self::Css => "css",
            Self::Text => "text",
            Self::Image => "image",
            Self::Binary => "binary",
        }
    }

    /// The kinds it keeps (empty for `All`).
    fn kinds(self) -> Vec<MimeKind> {
        match self {
            Self::All => Vec::new(),
            Self::Html => vec![MimeKind::Html],
            Self::Json => vec![MimeKind::Json],
            Self::Script => vec![MimeKind::Script],
            Self::Xml => vec![MimeKind::Xml],
            Self::Css => vec![MimeKind::Css],
            Self::Text => vec![MimeKind::Text, MimeKind::Form, MimeKind::Multipart],
            Self::Image => vec![MimeKind::Image],
            Self::Binary => vec![MimeKind::Font, MimeKind::Media, MimeKind::Binary],
        }
    }
}

/// What the history shows. Session-only view state (kept in the Proxy
/// tool, which lives in `AppState`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryFilter {
    /// Case-insensitive substring over URL, host and headers.
    pub text: String,
    /// Status classes to keep (empty: any status, and rows without one).
    pub status: BTreeSet<StatusClass>,
    /// MIME preset.
    pub mime: MimePreset,
    /// Hide images, fonts, CSS, scripts and media.
    pub hide_static: bool,
    /// The view's hide list (`[proxy] history_hide`, playtest B8): the
    /// classes the `assets` chip hides. Empty in a view that has none (the
    /// Logger), where the chip is not drawn. Kept by `Clear`.
    pub hide: HideSet,
    /// The hide list is applied. On in a fresh Proxy history
    /// ([`Self::set_hide_list`]); a session toggle like the others.
    pub hide_on: bool,
    /// Only requests with parameters.
    pub has_params: bool,
    /// Only in-scope requests (the store reads the live scope; with no
    /// scope rules everything is in scope).
    pub in_scope: bool,
    /// Only rows from these tools (empty: any; the Logger's source chips).
    pub sources: Vec<ToolSource>,
    /// Read `host:`, `method:`, `status:` and `source:` terms out of the
    /// text ([`parse_terms`]; the Logger). Kept by `Clear`.
    pub structured: bool,
    /// Search the raw request and response bodies too (U6, Space ▸ Find ▸
    /// search bodies; slower: a full scan). Only with filter text.
    pub search_bodies: bool,
}

/// What [`parse_terms`] found in a structured filter text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Terms {
    /// The words left over, searched for as one substring.
    pub text: String,
    /// `host:` (exact, case-insensitive; the last one wins). `host:a,b`
    /// matches any of them (U8, QA-2209): the first here, the rest in
    /// [`Terms::also_hosts`].
    pub host: Option<String>,
    /// The other names of a `host:a,b` term.
    pub also_hosts: Vec<String>,
    /// `port:` (exact; the last one wins). M9b: a service pivot's port.
    pub port: Option<u16>,
    /// `path:/api/v1` (U8, `map.md` G7): rows at or below a path, as the
    /// Map's "these requests in Traffic" writes it (the last one wins; it
    /// must start with `/`).
    pub path: Option<String>,
    /// `method:` (uppercased; `method:=x` exact, case kept; the last one
    /// wins).
    pub method: Option<String>,
    /// `status:404`, `status:4xx` or `status:400-499` (any of them).
    pub status: Vec<RangeInclusive<u16>>,
    /// `source:recast` (or `tool:`; any of them).
    pub sources: Vec<ToolSource>,
    /// `scan:q-…` (Q5): one scan task's rows, by its `session_id` (the last
    /// one wins).
    pub scan: Option<hexe_core::scanner::ScanId>,
}

/// A `status:` value: `404`, `4xx` or `400-499`.
fn status_term(v: &str) -> Option<RangeInclusive<u16>> {
    let v = v.to_ascii_lowercase();
    if let Some(d) = v.strip_suffix("xx") {
        let d: u16 = d.parse().ok().filter(|d| (1..=9).contains(d))?;
        return Some(d * 100..=d * 100 + 99);
    }
    if let Some((a, b)) = v.split_once('-') {
        let (a, b): (u16, u16) = (a.parse().ok()?, b.parse().ok()?);
        return (a <= b).then_some(a..=b);
    }
    let s: u16 = v.parse().ok()?;
    Some(s..=s)
}

/// A `source:` value: a tool name (`proxy`, `recast`, `ritual`,
/// `scanner`, `extension` or `ext`; the old `repeater` reads as Recast and
/// `intruder` as Ritual) or an external tool's name.
fn source_term(v: &str) -> ToolSource {
    match v.to_ascii_lowercase().as_str() {
        "ext" => ToolSource::Extension,
        other => ToolSource::from_db(other),
    }
}

/// Splits a structured filter text into its `key:value` terms and the
/// words searched for. A term with an empty or unreadable value (`status:x`)
/// stays a word, so nothing typed is silently dropped. Words are joined by
/// one space.
pub fn parse_terms(text: &str) -> Terms {
    let mut t = Terms::default();
    let mut words: Vec<&str> = Vec::new();
    for word in text.split_whitespace() {
        let Some((key, value)) = word.split_once(':') else {
            words.push(word);
            continue;
        };
        if value.is_empty() {
            words.push(word);
            continue;
        }
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                let mut names = value
                    .split(',')
                    .filter(|h| !h.is_empty())
                    .map(str::to_owned);
                match names.next() {
                    Some(first) => {
                        t.host = Some(first);
                        t.also_hosts = names.take(hexe_core::history::MAX_ALSO_HOSTS).collect();
                    }
                    None => words.push(word),
                }
            }
            "port" => match value.parse::<u16>() {
                Ok(p) => t.port = Some(p),
                Err(_) => words.push(word),
            },
            // `method:=get` is exact (case kept: a method is case-sensitive
            // and a Map method row hands it on as sent, EG5); `method:get`
            // reads as `GET`, as typed today.
            "method" => match value.strip_prefix('=') {
                Some("") => words.push(word),
                Some(exact) => t.method = Some(exact.to_owned()),
                None => t.method = Some(value.to_ascii_uppercase()),
            },
            "path" if value.starts_with('/') => t.path = Some(value.to_owned()),
            "status" => match status_term(value) {
                Some(r) => t.status.push(r),
                None => words.push(word),
            },
            "scan" => match hexe_core::scanner::ScanId::parse(value) {
                Some(id) => t.scan = Some(id),
                None => words.push(word),
            },
            "source" | "tool" => {
                let s = source_term(value);
                if !t.sources.contains(&s) {
                    t.sources.push(s);
                }
            }
            _ => words.push(word),
        }
    }
    t.text = words.join(" ");
    t
}

impl HistoryFilter {
    /// True when anything narrows the history. Whitespace-only text is
    /// not searched for, so it does not count.
    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty()
            || !self.status.is_empty()
            || self.mime != MimePreset::All
            || self.hide_static
            || self.hides()
            || self.has_params
            || self.in_scope
            || !self.sources.is_empty()
    }

    /// [`Self::is_active`] without the hide list: something the user set
    /// narrows the history.
    pub fn narrowed_by_hand(&self) -> bool {
        let mut f = self.clone();
        f.hide_on = false;
        f.is_active()
    }

    /// True while the view's hide list drops rows.
    pub fn hides(&self) -> bool {
        self.hide_on && !self.hide.is_empty()
    }

    /// True if the hide list, being on, hides `row`: the query's rule
    /// over a summary in hand (`HideSet::hides`; QA-2902).
    pub fn hides_row(&self, row: &HistorySummary) -> bool {
        self.hides() && self.hide.hides(row)
    }

    /// Sets the view's hide list (the config value). A list that differs
    /// from the one in effect is applied at once, so a fresh view and a
    /// changed setting both start hidden (an empty list hides nothing); the
    /// same list again leaves the session's toggle alone. True if the
    /// filter changed.
    pub fn set_hide_list(&mut self, list: HideSet) -> bool {
        if self.hide == list {
            return false;
        }
        let before = self.hides();
        self.hide = list;
        self.hide_on = !list.is_empty();
        // Changed while applied (or newly applied): the rows differ.
        before || self.hides()
    }

    /// What the hide list hides, for the screen: `images, media, CSS,
    /// fonts, source maps`.
    pub fn hide_text(&self) -> String {
        hide_text(self.hide)
    }

    /// Shows or hides rows from `source` (a Logger source chip).
    pub fn toggle_source(&mut self, source: &ToolSource) {
        if let Some(i) = self.sources.iter().position(|s| s == source) {
            self.sources.remove(i);
        } else {
            self.sources.push(source.clone());
        }
    }

    /// Applies a quick toggle (`Clear` resets everything, text included).
    pub fn toggle(&mut self, t: FilterToggle) {
        match t {
            FilterToggle::Status(c) => {
                if !self.status.remove(&c) {
                    self.status.insert(c);
                }
            }
            FilterToggle::HideStatic => self.hide_static = !self.hide_static,
            FilterToggle::HideList => self.hide_on = !self.hide_on && !self.hide.is_empty(),
            FilterToggle::HasParams => self.has_params = !self.has_params,
            FilterToggle::InScope => self.in_scope = !self.in_scope,
            FilterToggle::MimeNext => self.mime = self.mime.next(),
            FilterToggle::Clear => {
                // The hide list goes off with the rest ("clear" shows
                // every row); the list itself stays for the chip.
                *self = Self {
                    structured: self.structured,
                    hide: self.hide,
                    ..Self::default()
                }
            }
            FilterToggle::Reset => {
                // As the view opens: nothing set by hand, the list on.
                *self = Self {
                    structured: self.structured,
                    hide: self.hide,
                    hide_on: !self.hide.is_empty(),
                    ..Self::default()
                }
            }
        }
    }

    /// True if toggle `t` is currently on (for chip styling).
    pub fn is_on(&self, t: FilterToggle) -> bool {
        match t {
            FilterToggle::Status(c) => self.status.contains(&c),
            FilterToggle::HideStatic => self.hide_static,
            FilterToggle::HideList => self.hides(),
            FilterToggle::HasParams => self.has_params,
            FilterToggle::InScope => self.in_scope,
            FilterToggle::MimeNext => self.mime != MimePreset::All,
            FilterToggle::Clear | FilterToggle::Reset => false,
        }
    }

    /// Writes the filter into `q`. A MIME preset keeps only its kinds (so
    /// rows without a response are not shown); "hide static" drops the
    /// static kinds and keeps rows without a response (failed or dropped
    /// requests are never static).
    pub fn apply(&self, q: &mut HistoryQuery) {
        let terms = if self.structured {
            parse_terms(&self.text)
        } else {
            Terms {
                text: self.text.trim().to_owned(),
                ..Terms::default()
            }
        };
        q.text = (!terms.text.is_empty()).then_some(terms.text);
        q.search_bodies = self.search_bodies && q.text.is_some();
        q.status = self.status.iter().map(|c| c.range()).collect();
        q.status.extend(terms.status);
        q.host = terms.host;
        q.also_hosts = terms.also_hosts;
        q.port = terms.port;
        q.path_prefix = terms.path;
        q.method = terms.method;
        // Q5: `scan:<id>` lists one scan task's own rows (its session id).
        q.session_id = terms.scan.map(|id| id.session());
        q.sources = self.sources.clone();
        for s in terms.sources {
            if !q.sources.contains(&s) {
                q.sources.push(s);
            }
        }
        let mut kinds = self.mime.kinds();
        q.exclude_mime = Vec::new();
        if self.hide_static {
            if kinds.is_empty() {
                q.exclude_mime = STATIC.to_vec();
            } else {
                kinds.retain(|k| !STATIC.contains(k));
                if kinds.is_empty() {
                    // Only static kinds were asked for and all are hidden:
                    // `Empty` keeps the query meaningful (bodiless responses).
                    kinds.push(MimeKind::Empty);
                }
            }
        }
        q.mime = kinds;
        q.hide = if self.hides() {
            self.hide
        } else {
            HideSet::NONE
        };
        q.has_params = self.has_params;
        q.in_scope_only = self.in_scope;
    }
}

/// A hide list in words: `images, media, CSS, fonts, source maps`
/// (`nothing` when empty).
pub fn hide_text(list: HideSet) -> String {
    let words: Vec<&str> = list
        .classes()
        .map(|c| match c {
            HideClass::Image => "images",
            HideClass::Media => "media",
            HideClass::Css => "CSS",
            HideClass::Font => "fonts",
            HideClass::Script => "scripts",
            HideClass::SourceMap => "source maps",
        })
        .collect();
    if words.is_empty() {
        "nothing".to_owned()
    } else {
        words.join(", ")
    }
}

/// The filter fields' one-line input: the app's shared input (E8), kept
/// under this name for its users.
pub use crate::line_input::LineInput;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};

    fn k(key: Key) -> KeyChord {
        KeyChord::new(Mods::NONE, key)
    }

    /// Regression (V2): Shift+letter typed a lowercase letter, because
    /// chords store letters lowercase with a shift modifier.
    #[test]
    fn shifted_letters_type_capitals() {
        let mut f = LineInput::default();
        let shift = Mods {
            shift: true,
            ..Mods::NONE
        };
        assert_eq!(f.key(&KeyChord::new(shift, Key::Char('o'))), Some(true));
        assert_eq!(f.key(&k(Key::Char('k'))), Some(true));
        assert_eq!(f.text(), "Ok");
    }

    /// Q5: `scan:<id>` selects one scan task's rows by its session id; a
    /// value that is not a scan id stays a searched word.
    #[test]
    fn scan_term_selects_a_task_session() {
        let id = hexe_core::scanner::ScanId::generate();
        let f = HistoryFilter {
            text: format!("scan:{id} /search"),
            structured: true,
            ..HistoryFilter::default()
        };
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.session_id, Some(id.session()));
        assert_eq!(q.text.as_deref(), Some("/search"));
        let t = parse_terms("scan:quick-7");
        assert!(t.scan.is_none());
        assert_eq!(t.text, "scan:quick-7");
    }

    /// U8 (`map.md` G7): `path:` narrows to a path node's rows; a value
    /// that is not a path stays a searched word.
    #[test]
    fn path_term_selects_a_path_prefix() {
        let f = HistoryFilter {
            text: "host:shop.acme.test port:443 path:/api/v1".into(),
            structured: true,
            ..HistoryFilter::default()
        };
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.path_prefix.as_deref(), Some("/api/v1"));
        assert_eq!(q.port, Some(443));
        assert_eq!(q.text, None);
        let t = parse_terms("path:api");
        assert!(t.path.is_none());
        assert_eq!(t.text, "path:api");
    }

    /// QA B7 minor: whitespace-only text is not an active filter.
    #[test]
    fn whitespace_text_is_not_a_filter() {
        let mut f = HistoryFilter {
            text: "   \t".into(),
            ..HistoryFilter::default()
        };
        assert!(!f.is_active());
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.text, None);
        f.text = " a ".into();
        assert!(f.is_active());
    }

    #[test]
    fn input_edits_by_char_not_byte() {
        let mut f = LineInput::default();
        for c in "aéb".chars() {
            assert_eq!(f.key(&k(Key::Char(c))), Some(true));
        }
        assert_eq!(f.key(&k(Key::Left)), Some(false));
        assert_eq!(f.key(&k(Key::Backspace)), Some(true));
        assert_eq!(f.text(), "ab");
        assert_eq!(f.key(&k(Key::Home)), Some(false));
        assert_eq!(f.key(&k(Key::Delete)), Some(true));
        assert_eq!(f.text(), "b");
        assert_eq!(f.key(&k(Key::Backspace)), Some(false), "at start");
        assert_eq!(f.key(&k(Key::Enter)), None);
        let ctrl_u = KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::Char('u'),
        );
        assert_eq!(f.key(&ctrl_u), Some(true));
        assert_eq!(f.text(), "");
    }

    #[test]
    fn input_drops_controls_and_caps_length() {
        let mut f = LineInput::with_text("");
        f.insert_str("a\nb\x1b[2Jc\t");
        assert_eq!(f.text(), "ab[2Jc");
        f.insert_str(&"x".repeat(crate::line_input::FILTER_INPUT_CHARS * 2));
        assert_eq!(
            f.text().chars().count(),
            crate::line_input::FILTER_INPUT_CHARS
        );
    }

    #[test]
    fn filter_maps_to_the_query() {
        let mut f = HistoryFilter::default();
        assert!(!f.is_active());
        f.text = "  login ".into();
        f.toggle(FilterToggle::Status(StatusClass::ClientError));
        f.toggle(FilterToggle::Status(StatusClass::ServerError));
        f.toggle(FilterToggle::HideStatic);
        f.toggle(FilterToggle::HasParams);
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.text.as_deref(), Some("login"));
        assert_eq!(q.status, vec![400..=499, 500..=599]);
        assert!(q.has_params);
        // Hide static excludes (rows without a response stay visible).
        assert!(q.mime.is_empty());
        assert!(q.exclude_mime.contains(&MimeKind::Image));
        assert!(!q.exclude_mime.contains(&MimeKind::Html));
        f.toggle(FilterToggle::MimeNext);
        assert_eq!(f.mime, MimePreset::Html);
        f.apply(&mut q);
        assert_eq!(q.mime, vec![MimeKind::Html]);
        assert!(q.exclude_mime.is_empty());
        f.mime = MimePreset::Image;
        f.apply(&mut q);
        assert_eq!(q.mime, vec![MimeKind::Empty], "image minus static");
        f.toggle(FilterToggle::Clear);
        assert!(!f.is_active());
        f.apply(&mut q);
        assert_eq!(q.text, None);
        assert!(q.mime.is_empty() && q.exclude_mime.is_empty() && q.status.is_empty());
    }

    /// G3: the Logger's structured terms; Proxy history (unstructured)
    /// searches the same text literally.
    #[test]
    fn structured_terms_map_to_the_query() {
        let t = parse_terms(
            "  host:Shop.test  method:post status:4xx status:200-204 status:302 \
             source:Recast tool:ext  admin  panel status:x status: nope:1 ",
        );
        assert_eq!(t.host.as_deref(), Some("Shop.test"));
        assert!(t.also_hosts.is_empty());
        // U8 (QA-2209): `host:a,b` is any of them.
        let many = parse_terms("host:a.test,b.test,,c.test x");
        assert_eq!(many.host.as_deref(), Some("a.test"));
        assert_eq!(many.also_hosts, ["b.test", "c.test"]);
        assert_eq!(many.text, "x");
        assert_eq!(t.method.as_deref(), Some("POST"));
        assert_eq!(t.status, vec![400..=499, 200..=204, 302..=302]);
        assert_eq!(t.sources, vec![ToolSource::Recast, ToolSource::Extension]);
        assert_eq!(t.text, "admin panel status:x status: nope:1");
        for bad in ["0xx", "10xx", "500-400", "-1", "70000"] {
            assert_eq!(status_term(bad), None, "{bad}");
        }
        assert_eq!(
            source_term("ffuf"),
            ToolSource::Tool("ffuf".into()),
            "external tools by name"
        );
        // The tools' names before the Repeater → Recast and Intruder →
        // Ritual renames still work.
        assert_eq!(source_term("Repeater"), ToolSource::Recast);
        assert_eq!(source_term("intruder"), ToolSource::Ritual);

        let mut f = HistoryFilter {
            text: "method:get /login".into(),
            structured: true,
            ..HistoryFilter::default()
        };
        f.toggle(FilterToggle::Status(StatusClass::Success));
        f.toggle_source(&ToolSource::Proxy);
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.text.as_deref(), Some("/login"));
        assert_eq!(q.method.as_deref(), Some("GET"));
        assert_eq!(q.status, vec![200..=299]);
        assert_eq!(q.sources, vec![ToolSource::Proxy]);
        f.toggle_source(&ToolSource::Proxy);
        assert!(f.sources.is_empty());
        f.toggle(FilterToggle::Clear);
        assert!(f.structured && !f.is_active(), "clear keeps the mode");

        f.structured = false;
        f.text = "method:get".into();
        f.apply(&mut q);
        assert_eq!(q.text.as_deref(), Some("method:get"));
        assert_eq!(q.method, None);
    }

    /// EG5: `method:=x` keeps the method's case (a method is
    /// case-sensitive; a Map method row hands on `get` as sent), while a
    /// typed `method:get` still reads as `GET`.
    #[test]
    fn an_exact_method_term_keeps_its_case() {
        assert_eq!(parse_terms("method:get").method.as_deref(), Some("GET"));
        assert_eq!(parse_terms("method:=get").method.as_deref(), Some("get"));
        assert_eq!(parse_terms("method:=GET").method.as_deref(), Some("GET"));
        assert_eq!(
            parse_terms("method:=PoSt x").method.as_deref(),
            Some("PoSt")
        );
        // An empty exact value stays a word, as any empty term.
        let t = parse_terms("method:= x");
        assert_eq!(t.method, None);
        assert_eq!(t.text, "method:= x");
        // Through the query: the store compares exactly.
        let f = HistoryFilter {
            text: "host:a.test method:=get".into(),
            structured: true,
            ..HistoryFilter::default()
        };
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.method.as_deref(), Some("get"));
        assert_eq!(q.text, None);
    }

    /// Playtest B8: the hide list is its own toggle. A plain filter has
    /// none; a set list starts applied, reaches the query, is turned off
    /// by its toggle and by `Clear` (the list itself kept), and never
    /// touches what `static` excludes.
    #[test]
    fn the_hide_list_is_a_toggle_of_its_own() {
        let mut f = HistoryFilter::default();
        assert!(f.hide.is_empty() && !f.hides() && !f.is_active());
        f.toggle(FilterToggle::HideList);
        assert!(!f.hides(), "no list: nothing to turn on");

        assert!(f.set_hide_list(HideSet::DEFAULT));
        assert!(f.hides() && f.is_active() && !f.narrowed_by_hand());
        assert!(f.is_on(FilterToggle::HideList) && !f.is_on(FilterToggle::HideStatic));
        assert!(!f.set_hide_list(HideSet::DEFAULT), "the same list again");
        assert_eq!(f.hide_text(), "images, media, CSS, fonts, source maps");
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        assert_eq!(q.hide, HideSet::DEFAULT);
        assert!(q.exclude_mime.is_empty() && q.mime.is_empty());

        f.toggle(FilterToggle::HideList);
        f.apply(&mut q);
        assert!(!f.is_active() && q.hide.is_empty());
        f.toggle(FilterToggle::HideList);
        f.toggle(FilterToggle::HasParams);
        assert!(f.narrowed_by_hand());
        f.toggle(FilterToggle::Clear);
        assert!(!f.is_active(), "clear shows every row");
        assert_eq!(f.hide, HideSet::DEFAULT, "the chip stays");
        f.toggle(FilterToggle::HideList);
        assert!(f.hides());

        // `static` is as it was, scripts included.
        f.toggle(FilterToggle::HideStatic);
        f.apply(&mut q);
        assert_eq!(q.exclude_mime, STATIC.to_vec());
        assert!(STATIC.contains(&MimeKind::Script));
        assert_eq!(hide_text(HideSet::NONE), "nothing");
    }

    #[test]
    fn mime_cycle_wraps() {
        let mut p = MimePreset::All;
        for _ in 0..MimePreset::CYCLE.len() {
            p = p.next();
        }
        assert_eq!(p, MimePreset::All);
    }
}
