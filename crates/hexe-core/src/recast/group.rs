//! Recast **groups** (Q3, `docs/design/recast-groups.md`): an ordered set of
//! Recast tabs (the *members*) plus a send mode, cast together through the
//! shared send plan (`crate::send`).
//!
//! A group holds no request bytes: each member is a [`TabId`], so the tab
//! stays the one source of truth (editing a member is editing its tab). A tab
//! is in **at most one** group; a tab in no group is a regular Recast tab.
//! Groups live in [`RecastSet`](super::RecastSet) next to the tabs and are
//! saved with them (`recast.json`, version 2).
//!
//! **Captures** belong to the member whose response produces them; a later
//! member reads one as `{{name}}` in its own bytes (the F2 `{{var}}`
//! mechanism). Every capture is required: a value that is not found stops the
//! cast before the next member, which is never sent with a literal
//! `{{name}}`. Captured values are runtime only.
//!
//! Nothing here sends anything: adding, moving, reordering or renaming is
//! plain state (rule 9); only [`RecastEngine::send_group`](super::RecastEngine::send_group)
//! casts.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::tab::TabId;
use crate::send::{Capture, CaptureSource, CaptureVia};

/// Most members a group holds (proposal; design note §10).
pub const MAX_MEMBERS: usize = 16;
/// Most groups a set holds (proposal).
pub const MAX_GROUPS: usize = 64;
/// Most captures one member defines (proposal).
pub const MAX_CAPTURES: usize = 8;
/// Compiled-size limit of a capture regex, in bytes (proposal).
pub const CAPTURE_REGEX_LIMIT: usize = 64 * 1024;
/// Longest group name, in characters (like a tab title).
pub const NAME_MAX_CHARS: usize = 40;
/// Longest capture name, in characters.
pub const CAPTURE_NAME_MAX: usize = 32;
/// Longest capture expression kept, in bytes.
pub const CAPTURE_EXPR_MAX: usize = 4096;

/// Id of a group within a set. Never reused within a session.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct GroupId(pub u64);

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "group {}", self.0)
    }
}

/// How a group is cast: the brief's four send modes, in this order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupMode {
    /// The shown member only, like a single cast (`one request`).
    OneRequest,
    /// Every member in order over one keep-alive connection per run of
    /// consecutive members with the same target (`sequence, one
    /// connection`). The default.
    #[default]
    SequenceOneConnection,
    /// Every member in order, a new connection for each (`sequence,
    /// separate connections`).
    SequenceSeparateConnections,
    /// Every member together: each request's last byte held back and
    /// released at once, one HTTP/1.1 connection each (`at once, single
    /// packet` — last-byte sync, not one TCP packet). No value can pass.
    AtOnce,
}

/// The truth beside `at once, single packet` (design note §8).
pub const AT_ONCE_NOTE: &str = "last byte held, then sent together · HTTP/1.1, one connection each";

impl GroupMode {
    /// The four modes in the brief's order.
    pub const ALL: [GroupMode; 4] = [
        Self::OneRequest,
        Self::SequenceOneConnection,
        Self::SequenceSeparateConnections,
        Self::AtOnce,
    ];

    /// The brief's words for the mode (the chip, the dialog, the menu).
    pub const fn label(self) -> &'static str {
        match self {
            Self::OneRequest => "one request",
            Self::SequenceOneConnection => "sequence, one connection",
            Self::SequenceSeparateConnections => "sequence, separate connections",
            Self::AtOnce => "at once, single packet",
        }
    }

    /// What the mode does, in one line (`docs/ux/recast.md` §B.2). Never
    /// claims more than last-byte sync over HTTP/1.1 for the race.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::OneRequest => "casts the shown item only, like Cast",
            Self::SequenceOneConnection => {
                "one after another over one connection; a captured value reaches the next"
            }
            Self::SequenceSeparateConnections => {
                "one after another, a new connection for each; captures still pass"
            }
            Self::AtOnce => {
                "all together · last byte held, then sent together · HTTP/1.1, one connection each"
            }
        }
    }

    /// What the mode really does, shown beside its name wherever the mode
    /// is shown or chosen: only `at once, single packet` has one (it is the
    /// user's name; what is built is last-byte sync over HTTP/1.1, one
    /// connection per member — never one TCP packet or HTTP/2).
    pub const fn note(self) -> Option<&'static str> {
        match self {
            Self::AtOnce => Some(AT_ONCE_NOTE),
            _ => None,
        }
    }

    /// True when values can pass between members (every mode but the race
    /// and the single request).
    pub const fn passes_values(self) -> bool {
        matches!(
            self,
            Self::SequenceOneConnection | Self::SequenceSeparateConnections
        )
    }
}

/// Where a capture reads its value from (the dialog's `Where`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureWhere {
    /// A named response header's value.
    Header,
    /// A dotted path into a JSON body (`data.csrf`, a leading `$.` allowed).
    Json,
    /// A regex over the body; group 1 if it has one, else the whole match.
    #[default]
    Regex,
}

impl CaptureWhere {
    /// All three, in the dialog's order.
    pub const ALL: [CaptureWhere; 3] = [Self::Header, Self::Json, Self::Regex];

    /// `header` / `json` / `regex`.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Json => "json",
            Self::Regex => "regex",
        }
    }
}

/// One value a member lifts out of its response for later members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureDef {
    /// The `{{name}}` later members write.
    pub name: String,
    /// Where it is read from.
    #[serde(default)]
    pub from: CaptureWhere,
    /// The header name, JSON path or regex.
    #[serde(default)]
    pub expr: String,
}

/// Why a capture definition cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CaptureError {
    /// The name is empty, too long, has a character outside
    /// `[A-Za-z0-9_.-]` or is reserved (`target.*`).
    #[error("name: letters, digits, _ . - only, up to {CAPTURE_NAME_MAX}, not target.*")]
    Name,
    /// The expression is empty.
    #[error("the expression is empty")]
    Empty,
    /// The expression is longer than [`CAPTURE_EXPR_MAX`].
    #[error("the expression is too long")]
    TooLong,
    /// The regex does not compile: `kind at offset`.
    #[error("regex does not compile: {0}")]
    Regex(String),
}

impl CaptureDef {
    /// A definition (not validated; see [`CaptureDef::validate`]).
    pub fn new(name: impl Into<String>, from: CaptureWhere, expr: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            from,
            expr: expr.into(),
        }
    }

    /// Checks the name and the expression (a regex is compiled with the
    /// [`CAPTURE_REGEX_LIMIT`] size limit).
    pub fn validate(&self) -> Result<(), CaptureError> {
        self.to_capture().map(|_| ())
    }

    /// The send-plan [`Capture`] for this definition (always `required`).
    pub fn to_capture(&self) -> Result<Capture, CaptureError> {
        if !valid_capture_name(&self.name) {
            return Err(CaptureError::Name);
        }
        let expr = self.expr.trim();
        if expr.is_empty() {
            return Err(CaptureError::Empty);
        }
        if expr.len() > CAPTURE_EXPR_MAX {
            return Err(CaptureError::TooLong);
        }
        let via = match self.from {
            CaptureWhere::Header => CaptureVia::Header(expr.to_owned()),
            CaptureWhere::Json => {
                let path = expr.strip_prefix("$.").or(expr.strip_prefix('$'));
                CaptureVia::Json(path.unwrap_or(expr).to_owned())
            }
            CaptureWhere::Regex => CaptureVia::Regex(Box::new(compile_regex(&self.expr)?)),
        };
        Ok(Capture {
            name: self.name.clone(),
            source: CaptureSource::Body,
            via,
            required: true,
        })
    }
}

/// A capture regex, compiled with the size limit; a syntax error names its
/// byte offset (`unclosed group at 4`).
fn compile_regex(pattern: &str) -> Result<regex::bytes::Regex, CaptureError> {
    if let Err(e) = regex_syntax::ast::parse::Parser::new().parse(pattern) {
        return Err(CaptureError::Regex(format!(
            "{} at {}",
            e.kind(),
            e.span().start.offset
        )));
    }
    regex::bytes::RegexBuilder::new(pattern)
        .size_limit(CAPTURE_REGEX_LIMIT)
        .dfa_size_limit(CAPTURE_REGEX_LIMIT)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => {
                CaptureError::Regex("too large once compiled".to_owned())
            }
            other => CaptureError::Regex(
                other
                    .to_string()
                    .lines()
                    .rfind(|l| l.starts_with("error:"))
                    .map_or_else(
                        || "invalid pattern".to_owned(),
                        |l| l.trim_start_matches("error:").trim().to_owned(),
                    ),
            ),
        })
}

/// `[A-Za-z0-9_.-]{1,32}`, not `target.*` (those are seeded by the engine).
pub fn valid_capture_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= CAPTURE_NAME_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        && !name.starts_with("target.")
        && name != "target"
}

/// One member of a group: a tab, the values its response produces, and
/// whether it takes part in the shared cookie jar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMember {
    /// The tab.
    pub tab: TabId,
    /// Values read from this member's response, in order.
    pub captures: Vec<CaptureDef>,
    /// Joins the group's cookie jar (per-member opt-out; default on).
    pub use_cookie_jar: bool,
}

impl GroupMember {
    /// A member for `tab` with no captures, in the jar.
    pub fn new(tab: TabId) -> Self {
        Self {
            tab,
            captures: Vec::new(),
            use_cookie_jar: true,
        }
    }
}

/// A group: ordered members plus a send mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecastGroup {
    pub(crate) id: GroupId,
    pub(crate) name: String,
    pub(crate) mode: GroupMode,
    pub(crate) members: Vec<GroupMember>,
    pub(crate) shared_cookies: bool,
}

impl RecastGroup {
    /// The id.
    pub fn id(&self) -> GroupId {
        self.id
    }

    /// The name (`Group 1` until renamed).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The send mode.
    pub fn mode(&self) -> GroupMode {
        self.mode
    }

    /// The members, in cast order.
    pub fn members(&self) -> &[GroupMember] {
        &self.members
    }

    /// The member for `tab`, if it is one.
    pub fn member(&self, tab: TabId) -> Option<&GroupMember> {
        self.members.iter().find(|m| m.tab == tab)
    }

    /// Where `tab` sits among the members (0-based).
    pub fn position(&self, tab: TabId) -> Option<usize> {
        self.members.iter().position(|m| m.tab == tab)
    }

    /// True when the members share one cookie jar (default on).
    pub fn shared_cookies(&self) -> bool {
        self.shared_cookies
    }

    /// Every capture name some member defines, in member order.
    pub fn capture_names(&self) -> Vec<&str> {
        self.members
            .iter()
            .flat_map(|m| m.captures.iter().map(|c| c.name.as_str()))
            .collect()
    }
}

/// Why a group operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GroupError {
    /// No group has this id.
    #[error("no such group")]
    NoSuchGroup,
    /// No tab has this id.
    #[error("no such Recast tab")]
    NoSuchTab,
    /// The tab is in no group.
    #[error("the tab is in no group")]
    NotMember,
    /// The group already holds [`MAX_MEMBERS`] members.
    #[error("A group holds up to {MAX_MEMBERS} items")]
    Full,
    /// The set already holds [`MAX_GROUPS`] groups.
    #[error("Up to {MAX_GROUPS} groups")]
    TooManyGroups,
    /// More than [`MAX_CAPTURES`] captures for one member.
    #[error("Up to {MAX_CAPTURES} captures per item")]
    TooManyCaptures,
    /// A capture definition is invalid.
    #[error("capture {name}: {error}")]
    Capture {
        /// The capture's name as given.
        name: String,
        /// What is wrong.
        error: CaptureError,
    },
}

/// The default name for the `n`th group: `Group n`.
pub(crate) fn default_name(n: usize) -> String {
    format!("Group {n}")
}

/// A user name made safe: trimmed, control characters dropped, at most
/// [`NAME_MAX_CHARS`]; `None` when nothing is left.
pub(crate) fn clean_name(name: &str) -> Option<String> {
    let clean: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX_CHARS)
        .collect();
    let clean = clean.trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}

// ---- serde ------------------------------------------------------------------

/// Serialisable form of a member.
#[derive(Serialize, Deserialize)]
pub(crate) struct MemberRepr {
    pub(crate) tab: TabId,
    #[serde(default, deserialize_with = "super::persist::bounded::vec")]
    pub(crate) captures: Vec<CaptureDef>,
    #[serde(default = "yes")]
    pub(crate) use_cookie_jar: bool,
}

/// Serialisable form of a group.
#[derive(Serialize, Deserialize)]
pub(crate) struct GroupRepr {
    #[serde(default)]
    pub(crate) id: GroupId,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) mode: GroupMode,
    #[serde(default, deserialize_with = "super::persist::bounded::vec")]
    pub(crate) members: Vec<MemberRepr>,
    #[serde(default = "yes")]
    pub(crate) shared_cookies: bool,
}

fn yes() -> bool {
    true
}

impl From<&RecastGroup> for GroupRepr {
    fn from(g: &RecastGroup) -> Self {
        Self {
            id: g.id,
            name: g.name.clone(),
            mode: g.mode,
            members: g
                .members
                .iter()
                .map(|m| MemberRepr {
                    tab: m.tab,
                    captures: m.captures.clone(),
                    use_cookie_jar: m.use_cookie_jar,
                })
                .collect(),
            shared_cookies: g.shared_cookies,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_names_follow_the_rule() {
        for ok in ["csrf", "a.b", "x-1", "_t", "a".repeat(32).as_str()] {
            assert!(valid_capture_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a b",
            "{{x}}",
            "target.host",
            "target",
            "é",
            &"a".repeat(33),
        ] {
            assert!(!valid_capture_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_bad_regex_names_its_offset() {
        let c = CaptureDef::new("csrf", CaptureWhere::Regex, "ab(cd");
        match c.validate() {
            Err(CaptureError::Regex(m)) => assert!(m.contains("at 2"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_huge_regex_is_refused_not_compiled_unbounded() {
        let c = CaptureDef::new("x", CaptureWhere::Regex, "(a{1000}){1000}");
        assert!(matches!(c.validate(), Err(CaptureError::Regex(_))));
    }

    #[test]
    fn json_paths_accept_a_leading_dollar() {
        let c = CaptureDef::new("csrf", CaptureWhere::Json, "$.data.csrf");
        match c.to_capture().map(|c| c.via) {
            Ok(CaptureVia::Json(p)) => assert_eq!(p, "data.csrf"),
            other => panic!("{other:?}"),
        }
        assert!(CaptureDef::new("c", CaptureWhere::Header, "  ")
            .validate()
            .is_err());
    }

    #[test]
    fn mode_words_never_overclaim() {
        for m in GroupMode::ALL {
            let all = format!("{} {}", m.label(), m.describe()).to_lowercase();
            assert!(!all.contains("tcp"), "{all}");
            assert!(!all.contains("http/2"), "{all}");
        }
        assert!(GroupMode::AtOnce
            .describe()
            .contains("last byte held, then sent together"));
        assert_eq!(GroupMode::AtOnce.note(), Some(AT_ONCE_NOTE));
        assert!(GroupMode::ALL
            .iter()
            .all(|m| !m.describe().contains("TCP") && !m.describe().contains("HTTP/2")));
        assert!(GroupMode::AtOnce.describe().contains("HTTP/1.1"));
    }

    #[test]
    fn names_are_cleaned_and_bounded() {
        assert_eq!(clean_name("  login\u{7} flow "), Some("login flow".into()));
        assert_eq!(clean_name("   "), None);
        assert_eq!(
            clean_name(&"x".repeat(100)).map(|s| s.chars().count()),
            Some(NAME_MAX_CHARS)
        );
    }
}
