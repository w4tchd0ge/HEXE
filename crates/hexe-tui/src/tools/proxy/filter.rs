//! The history filter (playtest E9: one filter language, the quick
//! toggles write its terms) and the single-line text input used by the
//! filter bar and the comment field.

use hexe_core::history::{HideClass, HideSet, HistoryQuery, HistorySummary, ToolSource};

use super::actions::FilterToggle;

use hexe_core::history::filter_lang::{self as lang, Field, FilterError, FilterHint, FilterQuery};

/// `since:` written by [`FilterToggle::Since`] (E2: the last five
/// minutes).
pub const SINCE_DEFAULT: &str = "5m";

/// `last:` written by [`FilterToggle::Last`] (E2: the newest rows).
pub const LAST_DEFAULT: u32 = 500;

/// The MIME quick filter, cycled by `history.filter.mime_next`: the
/// `mime:` term it writes.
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
    /// Unstructured text (and forms).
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

    /// Chip label and `mime:` value (`all`, `html`, …).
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

    /// The preset a `mime:` value names (`None`: another kind).
    fn of(value: &str) -> Option<Self> {
        Self::CYCLE
            .into_iter()
            .find(|p| p.label().eq_ignore_ascii_case(value))
    }
}

/// What the history shows (playtest E9): the filter text is the one
/// state; the chips are views of it and write their terms into it.
/// Session-only view state (kept in the tool, which lives in `AppState`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryFilter {
    /// The filter as typed: words (one substring over URL, host and
    /// headers) and `field:value` terms (`hexe_core`'s filter language).
    pub text: String,
    /// The last text that compiled: what the list shows while [`Self::text`]
    /// has an error (E9 §5: the last good result stays).
    good: String,
    /// The view's hide list (`[proxy] history_hide`, playtest B8): the
    /// classes the `assets` chip hides. Empty in a view that has none (the
    /// Logger), where the chip is not drawn. Kept by `Clear`.
    pub hide: HideSet,
    /// The hide list is applied unless the text says `assets:no` (or
    /// `assets:yes` with this off). On in a fresh Proxy history
    /// ([`Self::set_hide_list`]).
    pub hide_on: bool,
    /// Search the raw request and response bodies too (U6, Space ▸ Find ▸
    /// search bodies; slower: a full scan). Only with filter text.
    pub search_bodies: bool,
}

/// Parses and lowers a filter text.
fn compile(text: &str) -> Result<(FilterQuery, Vec<FilterHint>), FilterError> {
    let parsed = lang::parse(text)?;
    let query = lang::lower(&parsed)?;
    Ok((query, parsed.hints))
}

impl HistoryFilter {
    /// The text the list is filtered by: [`Self::text`] when it compiles,
    /// else the last that did.
    pub fn applied_text(&self) -> &str {
        if compile(&self.text).is_ok() {
            &self.text
        } else {
            &self.good
        }
    }

    /// What the applied text asks for.
    pub fn query(&self) -> FilterQuery {
        compile(self.applied_text())
            .map(|(q, _)| q)
            .unwrap_or_default()
    }

    /// Why the typed text cannot be used, if it cannot (the list keeps the
    /// last good result meanwhile).
    pub fn error(&self) -> Option<FilterError> {
        compile(&self.text).err()
    }

    /// Hints about the typed text (`stat:` is searched as text).
    pub fn hints(&self) -> Vec<FilterHint> {
        compile(&self.text).map(|(_, h)| h).unwrap_or_default()
    }

    /// Sets the typed text; it becomes the applied one if it compiles.
    /// True if the applied text changed.
    pub fn set_text(&mut self, text: &str) -> bool {
        let before = self.applied_text().to_owned();
        self.text = text.to_owned();
        if compile(text).is_ok() {
            self.good = text.to_owned();
        }
        self.applied_text() != before
    }

    /// Replaces the text with an edit of the applied one (a chip: it acts
    /// on what the list shows; a half-typed error is replaced).
    fn edit(&mut self, f: impl FnOnce(&str) -> Option<String>) {
        let base = self.applied_text().to_owned();
        if let Some(next) = f(&base) {
            self.set_text(&next);
        }
    }

    /// The text the filter field opens with: the filter, plus a space after
    /// a closing term so the next word typed starts a new one (PT-E9.1); a
    /// plain last word stays open to finish it.
    pub fn field_text(&self) -> String {
        let mut t = self.text.clone();
        let last = t.rsplit(char::is_whitespace).next().unwrap_or_default();
        if last.contains(':') && !last.ends_with([':', ',']) {
            t.push(' ');
        }
        t
    }

    /// True if the applied text is words only (no term): the moment for
    /// the filter-language tip.
    pub fn is_plain_text(&self) -> bool {
        let q = self.query();
        q.text.is_some() && FilterQuery { text: None, ..q }.is_empty()
    }

    /// True when anything narrows the history. Whitespace-only text is
    /// not searched for, so it does not count.
    pub fn is_active(&self) -> bool {
        !self.query().is_empty() || self.hides()
    }

    /// [`Self::is_active`] without the hide list: something the user set
    /// narrows the history.
    pub fn narrowed_by_hand(&self) -> bool {
        !self.query().is_empty()
    }

    /// True while the view's hide list drops rows.
    pub fn hides(&self) -> bool {
        !self.hide.is_empty() && self.query().assets.unwrap_or(self.hide_on)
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
        // A new list starts from its default: the session's `assets:` answer
        // was about the old one.
        self.set_flag(Field::Assets, None);
        // Changed while applied (or newly applied): the rows differ.
        before || self.hides()
    }

    /// What the hide list hides, for the screen: `images, media, CSS,
    /// fonts, source maps`.
    pub fn hide_text(&self) -> String {
        hide_text(self.hide)
    }

    /// The tools the filter keeps (`source:` terms; the Logger's chips).
    pub fn sources(&self) -> Vec<ToolSource> {
        self.query().sources
    }

    /// Shows or hides rows from `source` (a Logger source chip): its name
    /// joins or leaves the `source:` term.
    pub fn toggle_source(&mut self, source: &ToolSource) {
        let name = match source {
            ToolSource::Tool(n) => n.clone(),
            other => other.as_db(),
        };
        let on = self.sources().contains(source);
        self.edit(|t| {
            if on {
                lang::remove_values(t, Field::Source, |v| {
                    v.eq_ignore_ascii_case(&name)
                        || (source == &ToolSource::Extension && v.eq_ignore_ascii_case("ext"))
                })
            } else {
                lang::add_value(t, Field::Source, &name)
            }
        });
    }

    /// The exact hosts the filter keeps (`host:` terms without a `*`).
    pub fn hosts(&self) -> Vec<String> {
        self.query().hosts
    }

    /// Keeps only `host`'s rows, in place of any other plain `host:` term;
    /// every host's again when it is the only one kept. A negated host
    /// (`-host:cdn.test`) stays.
    pub fn pick_host(&mut self, host: &str) {
        let q = self.query();
        let only = q.host_globs.is_empty()
            && matches!(q.hosts.as_slice(), [one] if one.eq_ignore_ascii_case(host));
        self.edit(|t| {
            let rest = lang::remove_values(t, Field::Host, |_| true)?;
            if only {
                Some(rest)
            } else {
                lang::add_value(&rest, Field::Host, host)
            }
        });
    }

    /// Takes the plain `host:` terms out.
    pub fn clear_hosts(&mut self) {
        self.edit(|t| lang::remove_values(t, Field::Host, |_| true));
    }

    /// True while a plain `host:` term (a name or a glob) narrows the rows.
    pub fn narrows_hosts(&self) -> bool {
        let q = self.query();
        !q.hosts.is_empty() || !q.host_globs.is_empty()
    }

    /// The tags the filter keeps, as typed (`tag:` terms; TAGS).
    pub fn tags(&self) -> Vec<String> {
        lang::term_values(self.applied_text(), Field::Tag).unwrap_or_default()
    }

    /// The tag it is filtered by, when it is one.
    pub fn one_tag(&self) -> Option<String> {
        match self.tags().as_slice() {
            [one] if !one.contains('*') => hexe_core::tag::normalise(one).ok(),
            _ => None,
        }
    }

    /// Keeps only rows with `tag`, in place of any other plain `tag:`
    /// term; every row again when it is the one kept already.
    pub fn pick_tag(&mut self, tag: &str) {
        let only = self.one_tag().as_deref() == Some(tag);
        self.edit(|t| {
            let rest = lang::remove_values(t, Field::Tag, |_| true)?;
            if only {
                Some(rest)
            } else {
                lang::add_value(&rest, Field::Tag, tag)
            }
        });
    }

    /// The MIME preset the text names (`All` without a `mime:` term;
    /// `None`: a term with another value).
    pub fn mime(&self) -> Option<MimePreset> {
        let values = lang::term_values(self.applied_text(), Field::Mime).unwrap_or_default();
        match values.as_slice() {
            [] => Some(MimePreset::All),
            [one] => MimePreset::of(one),
            _ => None,
        }
    }

    /// A yes/no field set to `on`, or removed (`None`).
    fn set_flag(&mut self, field: Field, on: Option<bool>) {
        self.edit(|t| {
            let rest = lang::remove_field(t, field)?;
            Some(match on {
                Some(v) => {
                    let word = if v { "yes" } else { "no" };
                    lang::append_term(&rest, &format!("{}:{word}", field.name()))
                }
                None => rest,
            })
        });
    }

    /// A single-valued term set to `value`, or removed (`None`).
    fn set_single(&mut self, field: Field, value: Option<&str>) {
        self.edit(|t| {
            let rest = lang::remove_field(t, field)?;
            Some(match value {
                Some(v) => lang::append_term(&rest, &format!("{}:{v}", field.name())),
                None => rest,
            })
        });
    }

    /// Applies a quick toggle: it writes or removes its term (`Clear`
    /// empties the text, `Reset` also puts the hide list back on).
    pub fn toggle(&mut self, t: FilterToggle) {
        let on = self.is_on(t);
        match t {
            FilterToggle::Status(c) => self.edit(|text| {
                if on {
                    lang::remove_values(text, Field::Status, |v| {
                        lang::status_range(v) == Some(c.range())
                    })
                } else {
                    lang::add_value(text, Field::Status, c.label())
                }
            }),
            FilterToggle::HideStatic => self.set_flag(Field::Static, (!on).then_some(true)),
            FilterToggle::HasParams => self.set_flag(Field::Params, (!on).then_some(true)),
            FilterToggle::InScope => self.set_flag(Field::Scope, (!on).then_some(true)),
            FilterToggle::Marked => {
                self.set_single(Field::Mark, (!on).then_some("yes"));
            }
            FilterToggle::Noted => self.set_flag(Field::Note, (!on).then_some(true)),
            FilterToggle::HideList => {
                // The default (`hide_on`) needs no term; the other answer
                // is written (`assets:no` lifts a list on by default).
                let want = !self.hides() && !self.hide.is_empty();
                let term = (want != self.hide_on).then_some(want);
                self.set_flag(Field::Assets, term);
            }
            FilterToggle::MimeNext => {
                let next = self.mime().unwrap_or(MimePreset::All).next();
                let value = (next != MimePreset::All).then_some(next.label());
                self.set_single(Field::Mime, value);
            }
            FilterToggle::Since => {
                self.set_single(Field::Since, (!on).then_some(SINCE_DEFAULT));
            }
            FilterToggle::Last => {
                let n = LAST_DEFAULT.to_string();
                self.set_single(Field::Last, (!on).then_some(n.as_str()));
            }
            FilterToggle::Clear => {
                // The hide list goes off with the rest ("clear" shows
                // every row); the list itself stays for the chip.
                *self = Self {
                    hide: self.hide,
                    ..Self::default()
                }
            }
            FilterToggle::Reset => {
                // As the view opens: nothing set by hand, the list on.
                *self = Self {
                    hide: self.hide,
                    hide_on: !self.hide.is_empty(),
                    ..Self::default()
                }
            }
        }
    }

    /// True if toggle `t` is currently on (for chip styling).
    pub fn is_on(&self, t: FilterToggle) -> bool {
        let q = self.query();
        match t {
            FilterToggle::Status(c) => q.status.contains(&c.range()),
            FilterToggle::HideStatic => q.hide_static,
            FilterToggle::HideList => self.hides(),
            FilterToggle::HasParams => q.params == Some(true),
            FilterToggle::InScope => q.scope == Some(true),
            FilterToggle::MimeNext => !q.mime.is_empty(),
            FilterToggle::Since => q.since.is_some(),
            FilterToggle::Last => q.last.is_some(),
            FilterToggle::Marked => q.marked == Some(true),
            FilterToggle::Noted => q.noted == Some(true),
            FilterToggle::Clear | FilterToggle::Reset => false,
        }
    }

    /// The chip label of a toggle that names its value (`mime:json`,
    /// `since:5m`, `last:500`).
    pub fn value_label(&self, t: FilterToggle) -> Option<String> {
        let q = self.query();
        match t {
            FilterToggle::MimeNext => Some(match self.mime() {
                Some(p) => format!("mime:{}", p.label()),
                None => "mime:…".to_owned(),
            }),
            FilterToggle::Since => Some(match q.since {
                Some(d) => format!("since:{}", lang::duration_text(d)),
                None => format!("since:{SINCE_DEFAULT}"),
            }),
            FilterToggle::Last => Some(format!("last:{}", q.last.unwrap_or(LAST_DEFAULT))),
            _ => None,
        }
    }

    /// Writes the filter into `q`: the applied text's terms, the hide
    /// list (its default, or the text's `assets:`) and body search.
    pub fn apply(&self, q: &mut HistoryQuery) {
        let f = self.query();
        f.apply(q);
        q.search_bodies = self.search_bodies && q.text.is_some();
        q.hide = if self.hides() {
            self.hide
        } else {
            HideSet::NONE
        };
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
    /// PT-E9.1: the field opens ready for the next term, not mid-word.
    #[test]
    fn the_field_opens_after_a_closed_term() {
        let open = |t: &str| {
            let f = super::HistoryFilter {
                text: t.to_owned(),
                ..Default::default()
            };
            f.field_text()
        };
        assert_eq!(open(""), "");
        assert_eq!(open("logi"), "logi");
        assert_eq!(open("status:2xx"), "status:2xx ");
        assert_eq!(open("x status:2xx "), "x status:2xx ");
        assert_eq!(open("host:"), "host:");
        assert_eq!(open("status:4xx,"), "status:4xx,");
    }

    use super::*;
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};
    use crate::tools::proxy::actions::StatusClass;
    use hexe_core::history::MimeKind;

    fn k(key: Key) -> KeyChord {
        KeyChord::new(Mods::NONE, key)
    }

    fn filter(text: &str) -> HistoryFilter {
        let mut f = HistoryFilter::default();
        f.set_text(text);
        f
    }

    fn query(f: &HistoryFilter) -> HistoryQuery {
        let mut q = HistoryQuery::default();
        f.apply(&mut q);
        q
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

    /// Q5: `scan:<id>` selects one scan task's rows by its session id.
    #[test]
    fn scan_term_selects_a_task_session() {
        let id = hexe_core::scanner::ScanId::generate();
        let q = query(&filter(&format!("scan:{id} /search")));
        assert_eq!(q.session_id, Some(id.session()));
        assert_eq!(q.text.as_deref(), Some("/search"));
    }

    /// U8 (`map.md` G7): `path:` narrows to a path node's rows (the pivots'
    /// text), in Proxy history too since E9.
    #[test]
    fn path_term_selects_a_path_prefix() {
        let q = query(&filter("host:shop.acme.test port:443 path:/api/v1"));
        assert_eq!(q.path_prefix.as_deref(), Some("/api/v1"));
        assert_eq!(q.port, Some(443));
        assert_eq!(q.text, None);
    }

    /// QA B7 minor: whitespace-only text is not an active filter.
    #[test]
    fn whitespace_text_is_not_a_filter() {
        let mut f = filter("   \t");
        assert!(!f.is_active());
        assert_eq!(query(&f).text, None);
        f.set_text(" a ");
        assert!(f.is_active());
    }

    /// E9 §5: a text with an error keeps the last good filter applied; the
    /// error names the place.
    #[test]
    fn an_error_keeps_the_last_good_filter() {
        let mut f = filter("status:4xx");
        assert!(!f.set_text("status:4xx host:"), "nothing new applied");
        assert_eq!(f.applied_text(), "status:4xx");
        let e = f.error().expect("error");
        assert_eq!(&f.text[e.span.start..e.span.end], "host:");
        assert_eq!(query(&f).status, vec![400..=499]);
        assert!(f.set_text("status:4xx host:a.test"));
        assert!(f.error().is_none());
        assert_eq!(query(&f).host.as_deref(), Some("a.test"));
        // A chip acts on what the list shows.
        f.set_text("status:4xx (");
        f.toggle(FilterToggle::Status(StatusClass::ServerError));
        assert_eq!(f.text, "status:4xx,5xx host:a.test");
    }

    /// E2: `since:` and `last:` reach the query; their toggles write them.
    #[test]
    fn since_and_last_toggle_their_terms() {
        let mut f = filter("login");
        f.toggle(FilterToggle::Since);
        assert_eq!(f.text, "login since:5m");
        assert!(f.is_on(FilterToggle::Since));
        assert_eq!(
            f.value_label(FilterToggle::Since).as_deref(),
            Some("since:5m")
        );
        f.toggle(FilterToggle::Last);
        assert_eq!(f.text, "login since:5m last:500");
        let q = query(&f);
        assert_eq!(q.since, Some(std::time::Duration::from_secs(300)));
        assert_eq!(q.last, Some(500));
        f.toggle(FilterToggle::Since);
        f.toggle(FilterToggle::Last);
        assert_eq!(f.text, "login");
        assert!(!f.is_on(FilterToggle::Last));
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

    /// E9 §6: each toggle writes its term into the text, and the chips read
    /// the text back.
    #[test]
    fn filter_maps_to_the_query() {
        let mut f = filter("  login ");
        assert!(f.is_active());
        f.toggle(FilterToggle::Status(StatusClass::ClientError));
        f.toggle(FilterToggle::Status(StatusClass::ServerError));
        f.toggle(FilterToggle::HideStatic);
        f.toggle(FilterToggle::HasParams);
        assert_eq!(f.text, "login status:4xx,5xx static:yes params:yes");
        let q = query(&f);
        assert_eq!(q.text.as_deref(), Some("login"));
        assert_eq!(q.status, vec![400..=499, 500..=599]);
        assert!(q.has_params);
        // Hide static excludes (rows without a response stay visible).
        assert!(q.mime.is_empty());
        assert!(q.exclude_mime.contains(&MimeKind::Image));
        assert!(!q.exclude_mime.contains(&MimeKind::Html));
        f.toggle(FilterToggle::MimeNext);
        assert_eq!(f.mime(), Some(MimePreset::Html));
        let q = query(&f);
        assert_eq!(q.mime, vec![MimeKind::Html]);
        assert!(q.exclude_mime.is_empty());
        f.set_text("mime:image static:yes");
        assert_eq!(query(&f).mime, vec![MimeKind::Empty], "image minus static");
        // A typed status term lights its chip; the chip removes it.
        f.set_text("status:400..499 x");
        assert!(f.is_on(FilterToggle::Status(StatusClass::ClientError)));
        f.toggle(FilterToggle::Status(StatusClass::ClientError));
        assert_eq!(f.text, "x");
        f.toggle(FilterToggle::Clear);
        assert!(!f.is_active());
        let q = query(&f);
        assert_eq!(q.text, None);
        assert!(q.mime.is_empty() && q.exclude_mime.is_empty() && q.status.is_empty());
    }

    /// G3: the Logger's terms (`source:`, `method:`) and its source chips.
    #[test]
    fn source_chips_write_one_any_of_term() {
        let mut f = filter("method:get /login");
        f.toggle(FilterToggle::Status(StatusClass::Success));
        f.toggle_source(&ToolSource::Proxy);
        f.toggle_source(&ToolSource::Recast);
        assert_eq!(f.text, "method:get /login status:2xx source:proxy,recast");
        let q = query(&f);
        assert_eq!(q.text.as_deref(), Some("/login"));
        assert_eq!(q.method.as_deref(), Some("GET"));
        assert_eq!(q.status, vec![200..=299]);
        assert_eq!(q.sources, vec![ToolSource::Proxy, ToolSource::Recast]);
        f.toggle_source(&ToolSource::Proxy);
        f.toggle_source(&ToolSource::Recast);
        assert!(f.sources().is_empty());
        f.toggle_source(&ToolSource::Extension);
        assert_eq!(f.sources(), vec![ToolSource::Extension]);
        f.set_text("source:ext");
        f.toggle_source(&ToolSource::Extension);
        assert!(f.sources().is_empty(), "{}", f.text);
    }

    /// EG5: `method:=x` keeps the method's case.
    #[test]
    fn an_exact_method_term_keeps_its_case() {
        let q = query(&filter("host:a.test method:=get"));
        assert_eq!(q.method.as_deref(), Some("get"));
        assert_eq!(q.text, None);
        assert_eq!(query(&filter("method:get")).method.as_deref(), Some("GET"));
    }

    /// Playtest B8: the hide list is its own toggle. A plain filter has
    /// none; a set list starts applied, reaches the query, is turned off
    /// by its toggle (`assets:no`) and by `Clear` (the list itself kept),
    /// and never touches what `static` excludes.
    #[test]
    fn the_hide_list_is_a_toggle_of_its_own() {
        let mut f = HistoryFilter::default();
        assert!(f.hide.is_empty() && !f.hides() && !f.is_active());
        f.toggle(FilterToggle::HideList);
        assert!(!f.hides(), "no list: nothing to turn on");

        let mut f = HistoryFilter::default();
        assert!(f.set_hide_list(HideSet::DEFAULT));
        assert!(f.hides() && f.is_active() && !f.narrowed_by_hand());
        assert!(f.is_on(FilterToggle::HideList) && !f.is_on(FilterToggle::HideStatic));
        assert!(!f.set_hide_list(HideSet::DEFAULT), "the same list again");
        assert_eq!(f.hide_text(), "images, media, CSS, fonts, source maps");
        let q = query(&f);
        assert_eq!(q.hide, HideSet::DEFAULT);
        assert!(q.exclude_mime.is_empty() && q.mime.is_empty());

        f.toggle(FilterToggle::HideList);
        assert_eq!(f.text, "assets:no");
        assert!(!f.is_active() && query(&f).hide.is_empty());
        f.toggle(FilterToggle::HideList);
        assert_eq!(f.text, "");
        f.toggle(FilterToggle::HasParams);
        assert!(f.narrowed_by_hand());
        f.toggle(FilterToggle::Clear);
        assert!(!f.is_active(), "clear shows every row");
        assert_eq!(f.hide, HideSet::DEFAULT, "the chip stays");
        f.toggle(FilterToggle::HideList);
        assert!(f.hides());
        assert_eq!(f.text, "assets:yes");

        // `static` is as it was, scripts included.
        f.toggle(FilterToggle::HideStatic);
        let q = query(&f);
        assert_eq!(q.exclude_mime, lang::STATIC_KINDS.to_vec());
        assert!(lang::STATIC_KINDS.contains(&MimeKind::Script));
        assert_eq!(hide_text(HideSet::NONE), "nothing");
    }

    #[test]
    fn mime_cycle_wraps() {
        let mut p = MimePreset::All;
        for _ in 0..MimePreset::CYCLE.len() {
            p = p.next();
        }
        assert_eq!(p, MimePreset::All);
        let mut f = HistoryFilter::default();
        for _ in 0..MimePreset::CYCLE.len() {
            f.toggle(FilterToggle::MimeNext);
        }
        assert_eq!(f.text, "");
    }
}
