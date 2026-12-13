//! What a Ritual tab is configured to do (F3/F5 UI model): payload sets
//! with their processing rules, engine options and grep rules, plus the
//! request-count estimate. Turned into a core
//! [`AttackConfig`](hexe_core::ritual::AttackConfig) only when the
//! attack starts.
//!
//! A [`SetSetup`] keeps the fields of every payload type, so switching the
//! type back and forth never loses what was typed.

use std::path::PathBuf;
use std::time::Duration;

use hexe_core::ritual::{
    AttackOptions, AttackType, ByteRange, CaseMode, GrepExtract, GrepMatch, NumberBase,
    NumberRange, OracleData, OraclePayloads, PayloadCount, PayloadSet, PayloadSetConfig,
    PayloadSource, ProcessingRule, RecipeRule, MAX_REQUESTS,
};
use hexe_core::transmuter::{Base64Variant, HtmlEncodeMode, Transform, UrlEncodeMode};

/// Most items a simple list keeps (a paste can be huge; wordlists are
/// for big lists).
pub const MAX_LIST_ITEMS: usize = 100_000;

/// Most Oracle payloads one set mints (QA-112): each request records
/// a payload in the project, so a mistyped count must not fill the store.
pub const MAX_ORACLE_COUNT: u64 = 1_000_000;

/// The payload types the UI offers, in cycle order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetKind {
    /// Items typed or pasted in.
    SimpleList,
    /// A wordlist file, streamed.
    Wordlist,
    /// A number range.
    Numbers,
    /// Each item in several letter cases.
    CaseModification,
    /// A string repeated to growing lengths.
    CharBlocks,
    /// Empty payloads (resend the base request).
    Null,
    /// A fresh Oracle payload per request (K6).
    Oracle,
    /// Raw single bytes over a range (QC1). Only a Quick Cast sets it up;
    /// the type picker does not offer it ([`SetKind::ALL`]) and the Payloads
    /// view shows it read-only.
    Bytes,
}

impl SetKind {
    /// Every kind, in cycle order.
    pub const ALL: [SetKind; 7] = [
        Self::SimpleList,
        Self::Wordlist,
        Self::Numbers,
        Self::CaseModification,
        Self::CharBlocks,
        Self::Null,
        Self::Oracle,
    ];

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::SimpleList => "Simple list",
            Self::Wordlist => "Wordlist file",
            Self::Numbers => "Numbers",
            Self::CaseModification => "Case modification",
            Self::CharBlocks => "Character blocks",
            Self::Null => "Null payloads",
            Self::Oracle => "Oracle payloads",
            Self::Bytes => "Byte range",
        }
    }

    /// The kind `delta` steps on, wrapping.
    pub fn step(self, delta: i32) -> Self {
        cycle(&Self::ALL, self, delta)
    }
}

/// A wordlist path's check (done off the UI thread by the engine).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FileCheck {
    /// Not checked (no path, or no engine yet).
    #[default]
    Unchecked,
    /// The engine is checking it (`request` answers).
    Checking(u64),
    /// A regular file of this many bytes.
    Ok(u64),
    /// Refused, and why.
    Bad(String),
}

/// One payload set as the Payloads view edits it.
#[derive(Debug, Clone)]
pub struct SetSetup {
    /// Which generator is used.
    pub kind: SetKind,
    /// Simple list items, and the items of case modification.
    pub items: Vec<Vec<u8>>,
    /// Wordlist path as typed.
    pub path: String,
    /// The path's check.
    pub file: FileCheck,
    /// Number range.
    pub numbers: NumberRange,
    /// Case modes (case modification), in order.
    pub modes: Vec<CaseMode>,
    /// Character blocks: the repeated string.
    pub block: String,
    /// Character blocks: shortest, longest, step.
    pub block_lens: (usize, usize, usize),
    /// Null payloads: how many.
    pub nulls: u64,
    /// Oracle payloads: how many (one fresh payload each).
    pub oracle_count: u64,
    /// Oracle payloads: the request number as custom data.
    pub oracle_data: OracleData,
    /// Byte range (QC1): raw single bytes.
    pub bytes: ByteRange,
    /// Processing rules, in order.
    pub rules: Vec<ProcessingRule>,
}

impl Default for SetSetup {
    fn default() -> Self {
        Self {
            kind: SetKind::SimpleList,
            items: Vec::new(),
            path: String::new(),
            file: FileCheck::Unchecked,
            numbers: NumberRange::new(1, 10),
            modes: vec![CaseMode::AsIs, CaseMode::Lower, CaseMode::Upper],
            block: "A".to_owned(),
            block_lens: (1, 64, 16),
            nulls: 10,
            oracle_count: 10,
            oracle_data: OracleData::None,
            bytes: ByteRange::all(),
            rules: Vec::new(),
        }
    }
}

impl SetSetup {
    /// The core payload set.
    pub fn payload_set(&self) -> PayloadSet {
        match self.kind {
            SetKind::SimpleList => PayloadSet::SimpleList(self.items.clone()),
            SetKind::Wordlist => PayloadSet::Wordlist(PathBuf::from(self.path.trim())),
            SetKind::Numbers => PayloadSet::Numbers(self.numbers),
            SetKind::CaseModification => PayloadSet::CaseModification {
                items: self.items.clone(),
                modes: self.modes.clone(),
            },
            SetKind::CharBlocks => PayloadSet::CharBlocks {
                base: self.block.as_bytes().to_vec(),
                min_len: self.block_lens.0,
                max_len: self.block_lens.1,
                step: self.block_lens.2,
            },
            SetKind::Null => PayloadSet::Null(self.nulls),
            SetKind::Oracle => PayloadSet::Oracle(OraclePayloads {
                count: self.oracle_count,
                custom_data: self.oracle_data,
            }),
            SetKind::Bytes => PayloadSet::Bytes(self.bytes),
        }
    }

    /// The setup that reproduces `config` (QC1: a compiled Cast preloads a
    /// tab), or `None` for a set the UI cannot represent (an extension's
    /// generator).
    pub fn from_config(config: &PayloadSetConfig) -> Option<Self> {
        let mut s = Self {
            rules: config.processing.clone(),
            ..Self::default()
        };
        match &config.set {
            PayloadSet::SimpleList(items) => {
                s.kind = SetKind::SimpleList;
                s.items = items.clone();
            }
            PayloadSet::Wordlist(path) | PayloadSet::RuntimeFile(path) => {
                s.kind = SetKind::Wordlist;
                s.path = path.to_str()?.to_owned();
            }
            PayloadSet::Numbers(r) => {
                s.kind = SetKind::Numbers;
                s.numbers = *r;
            }
            PayloadSet::Bytes(r) => {
                s.kind = SetKind::Bytes;
                s.bytes = *r;
            }
            PayloadSet::CharBlocks {
                base,
                min_len,
                max_len,
                step,
            } => {
                s.kind = SetKind::CharBlocks;
                s.block = String::from_utf8(base.clone()).ok()?;
                s.block_lens = (*min_len, *max_len, *step);
            }
            PayloadSet::CaseModification { items, modes } => {
                s.kind = SetKind::CaseModification;
                s.items = items.clone();
                s.modes = modes.clone();
            }
            PayloadSet::Null(n) => {
                s.kind = SetKind::Null;
                s.nulls = *n;
            }
            PayloadSet::Oracle(o) => {
                s.kind = SetKind::Oracle;
                s.oracle_count = o.count;
                s.oracle_data = o.custom_data;
            }
            _ => return None,
        }
        Some(s)
    }

    /// The set plus its rules, for the attack.
    pub fn config(&self) -> PayloadSetConfig {
        PayloadSetConfig {
            set: self.payload_set(),
            processing: self.rules.clone(),
        }
    }

    /// Payloads the set will produce, as far as known without I/O. Runs
    /// on every frame: list kinds are counted without copying the items.
    pub fn count(&self) -> PayloadCount {
        let n = |x: usize| u64::try_from(x).unwrap_or(u64::MAX);
        match self.kind {
            SetKind::SimpleList => return PayloadCount::Exact(n(self.items.len())),
            SetKind::CaseModification => {
                return PayloadCount::AtMost(
                    n(self.items.len()).saturating_mul(n(self.modes.len())),
                )
            }
            _ => {}
        }
        let set = self.payload_set();
        if set.validate().is_err() {
            return PayloadCount::Exact(0);
        }
        set.count()
    }

    /// Why the set cannot be used as is (shown in the Payloads view).
    pub fn problem(&self) -> Option<String> {
        // Lists always validate; only the generators are checked (without
        // copying a list's items every frame).
        let list = matches!(self.kind, SetKind::SimpleList | SetKind::CaseModification);
        if !list {
            if let Err(e) = self.payload_set().validate() {
                return Some(e.to_string());
            }
        }
        match self.kind {
            SetKind::SimpleList if self.items.is_empty() => Some("The list is empty".to_owned()),
            SetKind::CaseModification if self.items.is_empty() => {
                Some("Add the items to vary".to_owned())
            }
            SetKind::CaseModification if self.modes.is_empty() => {
                Some("Pick at least one case".to_owned())
            }
            SetKind::Wordlist if self.path.trim().is_empty() => {
                Some("Set the wordlist file".to_owned())
            }
            SetKind::Wordlist => match &self.file {
                FileCheck::Bad(why) => Some(format!("Wordlist: {why}")),
                _ => None,
            },
            // QA-112: a zero count "finishes" at once and sends nothing.
            SetKind::Null if self.nulls == 0 => Some("Count must be at least 1".to_owned()),
            SetKind::Oracle if self.oracle_count == 0 => {
                Some("Count must be at least 1".to_owned())
            }
            SetKind::Oracle if self.oracle_count > MAX_ORACLE_COUNT => {
                Some(format!("Count is at most {}", thousands(MAX_ORACLE_COUNT)))
            }
            _ => None,
        }
    }
}

/// Everything a Ritual tab sends besides the template and points.
#[derive(Debug, Clone)]
pub struct AttackSetup {
    /// How payloads are distributed.
    pub attack_type: AttackType,
    /// Payload sets; at least as many as the type needs are kept.
    pub sets: Vec<SetSetup>,
    /// Engine settings (core defaults: 8 at once, no non-idempotent
    /// retries, redirects never followed).
    pub options: AttackOptions,
    /// Grep-match rules.
    pub grep_match: Vec<GrepMatch>,
    /// Grep-extract rules.
    pub grep_extract: Vec<GrepExtract>,
    /// Run grep rules on the response body only.
    pub grep_body_only: bool,
}

impl Default for AttackSetup {
    fn default() -> Self {
        Self {
            attack_type: AttackType::Single,
            sets: vec![SetSetup::default()],
            // QC3: Ritual sends the baseline row first unless unticked.
            options: AttackOptions {
                baseline: true,
                ..AttackOptions::default()
            },
            grep_match: Vec::new(),
            grep_extract: Vec::new(),
            grep_body_only: false,
        }
    }
}

impl AttackSetup {
    /// Payload sets the attack type needs for `points` points (at least 1,
    /// so the Payloads view always has one to edit).
    pub fn sets_needed(&self, points: usize) -> usize {
        self.attack_type.sets_needed(points).max(1)
    }

    /// Grows the set list to what `points` points need (never shrinks: a
    /// set configured for a removed point comes back with it).
    pub fn ensure_sets(&mut self, points: usize) {
        let need = self.sets_needed(points);
        while self.sets.len() < need {
            self.sets.push(SetSetup::default());
        }
    }

    /// Whether the attack for `points` points uses Oracle payloads.
    pub fn uses_oracle(&self, points: usize) -> bool {
        self.used_sets(points)
            .iter()
            .any(|s| s.kind == SetKind::Oracle)
    }

    /// The payload sets the attack uses for `points` points.
    pub fn used_sets(&self, points: usize) -> &[SetSetup] {
        let need = self.sets_needed(points).min(self.sets.len());
        self.sets.get(..need).unwrap_or(&[])
    }

    /// Requests the attack would send, as far as known without I/O.
    pub fn estimate(&self, points: usize) -> Estimate {
        if points == 0 {
            return Estimate::NoPoints;
        }
        let counts: Vec<PayloadCount> =
            self.used_sets(points).iter().map(SetSetup::count).collect();
        let mut at_most = false;
        let mut values = Vec::with_capacity(counts.len());
        for c in &counts {
            match c {
                PayloadCount::Exact(n) => values.push(u128::from(*n)),
                PayloadCount::AtMost(n) => {
                    at_most = true;
                    values.push(u128::from(*n));
                }
                PayloadCount::Unknown => return Estimate::Unknown,
            }
        }
        let n = u128::try_from(points).unwrap_or(u128::MAX);
        let total = match self.attack_type {
            AttackType::Single => values.first().copied().unwrap_or(0).checked_mul(n),
            AttackType::Mirror => Some(values.first().copied().unwrap_or(0)),
            AttackType::Paired => Some(values.iter().copied().min().unwrap_or(0)),
            AttackType::Combinations => values.iter().try_fold(1u128, |acc, &c| acc.checked_mul(c)),
        };
        // Checked, never wrapped or saturated: an overflow is "too many",
        // as is anything above the engine's cap (CQ-11).
        match total.map(u64::try_from) {
            Some(Ok(t)) if t > MAX_REQUESTS => Estimate::TooMany,
            Some(Ok(t)) if at_most => Estimate::AtMost(t),
            Some(Ok(t)) => Estimate::Exact(t),
            Some(Err(_)) | None => Estimate::TooMany,
        }
    }

    /// Engine options with the grep rules.
    pub fn options(&self) -> AttackOptions {
        self.options.clone()
    }
}

/// The request-count estimate shown in Payloads and the view strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estimate {
    /// No insertion points yet.
    NoPoints,
    /// Exactly this many.
    Exact(u64),
    /// At most this many (case modification drops duplicates).
    AtMost(u64),
    /// A wordlist: counted when the attack starts.
    Unknown,
    /// More than one attack may send ([`MAX_REQUESTS`], CQ-11).
    TooMany,
}

impl Estimate {
    /// `300 requests`, `≤ 300 requests`, `? requests (counted at start)`.
    pub fn label(self) -> String {
        match self {
            Self::NoPoints => "no positions".to_owned(),
            Self::Exact(n) => plural(n, "request"),
            Self::AtMost(n) => format!("≤ {}", plural(n, "request")),
            Self::Unknown => "counted at start".to_owned(),
            Self::TooMany => format!("too many requests · max {}", thousands(MAX_REQUESTS)),
        }
    }
}

/// `1 request`, `1,234 requests`.
pub fn plural(n: u64, what: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} {what}{s}", thousands(n))
}

/// `1234567` as `1,234,567`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `item` `delta` places on in `all`, wrapping.
pub fn cycle<T: Copy + PartialEq>(all: &[T], item: T, delta: i32) -> T {
    let n = i64::try_from(all.len()).unwrap_or(1).max(1);
    let i = all.iter().position(|x| *x == item).unwrap_or(0);
    let i = i64::try_from(i).unwrap_or(0);
    let next = (i + i64::from(delta)).rem_euclid(n);
    usize::try_from(next)
        .ok()
        .and_then(|j| all.get(j).copied())
        .unwrap_or(item)
}

/// Attack types in cycle order.
pub const ATTACK_TYPES: [AttackType; 4] = [
    AttackType::Single,
    AttackType::Mirror,
    AttackType::Paired,
    AttackType::Combinations,
];

/// Number bases in cycle order.
pub const BASES: [NumberBase; 3] = [NumberBase::Decimal, NumberBase::Hex, NumberBase::HexUpper];

/// Display name of a number base.
pub fn base_label(b: NumberBase) -> &'static str {
    match b {
        NumberBase::Decimal => "decimal",
        NumberBase::Hex => "hex",
        NumberBase::HexUpper => "HEX",
    }
}

/// Case modes in display order.
pub const CASE_MODES: [CaseMode; 5] = [
    CaseMode::AsIs,
    CaseMode::Lower,
    CaseMode::Upper,
    CaseMode::Capitalize,
    CaseMode::CapitalizeFirst,
];

/// Display name of a case mode.
pub fn case_label(m: CaseMode) -> &'static str {
    match m {
        CaseMode::AsIs => "as is",
        CaseMode::Lower => "lowercase",
        CaseMode::Upper => "UPPERCASE",
        CaseMode::Capitalize => "Capitalized",
        CaseMode::CapitalizeFirst => "First letter up",
    }
}

/// A processing rule the Payloads view can add, in cycle order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    /// Prepend text.
    Prefix,
    /// Append text.
    Suffix,
    /// Regex replace (`pattern` → `replacement`).
    Replace,
    /// Skip payloads matching a regex.
    Skip,
    /// URL-encode every byte that is not unreserved.
    UrlEncode,
    /// URL-decode.
    UrlDecode,
    /// Base64-encode.
    Base64Encode,
    /// Base64-decode.
    Base64Decode,
    /// HTML-encode special characters.
    HtmlEncode,
    /// Lowercase hex.
    HexEncode,
    /// MD5 digest.
    Md5,
    /// SHA-1 digest.
    Sha1,
    /// SHA-256 digest.
    Sha256,
    /// A saved Transmuter recipe, by library name (TX-T9).
    Recipe,
}

impl RuleKind {
    /// Every kind, in cycle order.
    pub const ALL: [RuleKind; 14] = [
        Self::Prefix,
        Self::Suffix,
        Self::Replace,
        Self::Skip,
        Self::UrlEncode,
        Self::UrlDecode,
        Self::Base64Encode,
        Self::Base64Decode,
        Self::HtmlEncode,
        Self::HexEncode,
        Self::Md5,
        Self::Sha1,
        Self::Sha256,
        Self::Recipe,
    ];

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Prefix => "Add prefix",
            Self::Suffix => "Add suffix",
            Self::Replace => "Match/replace",
            Self::Skip => "Skip if matches",
            // K2: a rule changes the payload itself, before it reaches a
            // point; the point's own encoding (Positions) comes after it.
            Self::UrlEncode => "URL-encode payload (rule)",
            Self::UrlDecode => "URL-decode",
            Self::Base64Encode => "Base64-encode",
            Self::Base64Decode => "Base64-decode",
            Self::HtmlEncode => "HTML-encode",
            Self::HexEncode => "Hex-encode",
            Self::Md5 => "MD5 hash",
            Self::Sha1 => "SHA-1 hash",
            Self::Sha256 => "SHA-256 hash",
            Self::Recipe => "Saved recipe",
        }
    }

    /// What the value field asks for, if the rule takes one.
    pub fn prompt(self) -> Option<&'static str> {
        match self {
            Self::Prefix => Some("Prefix"),
            Self::Suffix => Some("Suffix"),
            Self::Replace => Some("regex => replacement"),
            Self::Skip => Some("Skip regex"),
            Self::Recipe => Some("Recipe (library name)"),
            _ => None,
        }
    }

    /// The kind `delta` steps on, wrapping.
    pub fn step(self, delta: i32) -> Self {
        cycle(&Self::ALL, self, delta)
    }

    /// The rule for `value` (ignored by rules without one).
    pub fn rule(self, value: &str) -> Result<ProcessingRule, String> {
        let t = |t: Transform| Ok(ProcessingRule::Transform(t));
        match self {
            Self::Prefix => Ok(ProcessingRule::AddPrefix(value.as_bytes().to_vec())),
            Self::Suffix => Ok(ProcessingRule::AddSuffix(value.as_bytes().to_vec())),
            Self::Replace => {
                let Some((pattern, replacement)) = value.split_once(" => ") else {
                    return Err("Write it as regex => replacement".to_owned());
                };
                if pattern.is_empty() {
                    return Err("The regex is empty".to_owned());
                }
                Ok(ProcessingRule::MatchReplace {
                    pattern: pattern.to_owned(),
                    replacement: replacement.as_bytes().to_vec(),
                    case_insensitive: false,
                })
            }
            Self::Skip => {
                if value.is_empty() {
                    return Err("The regex is empty".to_owned());
                }
                Ok(ProcessingRule::SkipIfMatches {
                    pattern: value.to_owned(),
                    case_insensitive: false,
                })
            }
            Self::UrlEncode => t(Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            }),
            Self::UrlDecode => t(Transform::UrlDecode {
                strict: false,
                form: false,
            }),
            Self::Base64Encode => t(Transform::Base64Encode {
                variant: Base64Variant::Standard,
            }),
            Self::Base64Decode => t(Transform::Base64Decode),
            Self::HtmlEncode => t(Transform::HtmlEncode {
                mode: HtmlEncodeMode::KeyChars,
            }),
            Self::HexEncode => t(Transform::HexEncode),
            Self::Md5 => t(Transform::Md5),
            Self::Sha1 => t(Transform::Sha1),
            Self::Sha256 => t(Transform::Sha256),
            // Read from the library when the attack starts (a name that
            // is gone, or a recipe payloads refuse, stops the start).
            Self::Recipe => {
                let name = value.trim();
                if name.is_empty() {
                    return Err("Name a saved recipe".to_owned());
                }
                Ok(ProcessingRule::Recipe(RecipeRule::named(name)))
            }
        }
    }
}

/// The library name a typed `Saved recipe` value names (TX-T9 U2): a
/// library name, or a saved recipe's shown name, checked against the
/// library list when it is there (`shelf`; without it the name is read
/// when the attack starts). Refused for payloads, or unknown, it is an
/// error naming what is saved.
pub fn recipe_stem(
    text: &str,
    shelf: Option<&[hexe_core::recipe::ShelfRecipe]>,
) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err("Name a saved recipe".to_owned());
    }
    let Some(list) = shelf else {
        return Ok(name.to_owned());
    };
    let found = list
        .iter()
        .find(|r| r.stem == name)
        .or_else(|| list.iter().find(|r| r.recipe.name == name));
    let Some(r) = found else {
        let saved: Vec<&str> = list.iter().map(|r| r.stem.as_str()).collect();
        let saved = if saved.is_empty() {
            "none".to_owned()
        } else {
            saved.join(", ")
        };
        return Err(format!("No saved recipe \"{name}\" · saved: {saved}"));
    };
    if let Some(why) = crate::app::recipe_app::payload_refusal(&r.recipe) {
        return Err(format!("{}: {why}", r.stem));
    }
    Ok(r.stem.clone())
}

/// The `Saved recipe` menu (TX-T9 U2): one row per saved recipe (its
/// shown name, the library name in the key column when it differs),
/// payload refusals disabled with the reason; and the library names by
/// row, for [`crate::tools::ritual::actions::RitualCmd::AddRecipeRule`].
pub fn recipe_menu(
    list: &[hexe_core::recipe::ShelfRecipe],
) -> (Vec<String>, Vec<crate::menu::Entry>) {
    use crate::action::Action;
    use crate::menu::{Entry, Item};
    use crate::tools::ritual::actions::RitualCmd;
    let mut stems = Vec::new();
    let mut entries = Vec::new();
    for (n, r) in list.iter().enumerate() {
        stems.push(r.stem.clone());
        let mut item =
            Item::new(Action::Ritual(RitualCmd::AddRecipeRule(n))).label(r.recipe.name.clone());
        if crate::app::recipe_app::stem_differs(r) {
            item = item.note(r.stem.clone());
        }
        if let Some(why) = crate::app::recipe_app::payload_refusal(&r.recipe) {
            item = item
                .disabled_because(why.clone())
                // The toast drops the prefix the menu already says, so the
                // step and its reason survive the toast's width (QA-TX17-T8).
                .says(crate::ui::ellipsize(
                    why.strip_prefix("not for payloads · ").unwrap_or(&why),
                    48,
                ));
        }
        entries.push(Entry::Item(item));
    }
    (stems, entries)
}

/// One line describing a processing rule (`Add prefix "'"`).
pub fn rule_label(rule: &ProcessingRule) -> String {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    match rule {
        ProcessingRule::AddPrefix(p) => format!("Add prefix \"{}\"", text(p)),
        ProcessingRule::AddSuffix(s) => format!("Add suffix \"{}\"", text(s)),
        ProcessingRule::MatchReplace {
            pattern,
            replacement,
            ..
        } => format!("Replace /{pattern}/ with \"{}\"", text(replacement)),
        ProcessingRule::SkipIfMatches { pattern, .. } => format!("Skip if /{pattern}/"),
        ProcessingRule::Transform(t) => RuleKind::ALL
            .iter()
            .find(|k| matches!(k.rule(""), Ok(ProcessingRule::Transform(x)) if x == *t))
            // A transform the picker does not offer (a Cast's `encode`, QC1)
            // goes by its Transmuter title.
            .map_or_else(|| t.title().to_owned(), |k| k.label().to_owned()),
        ProcessingRule::Extension(p) => format!("Extension: {}", p.name()),
        ProcessingRule::Recipe(r) => format!("Recipe {}", r.name),
        // A newer core rule kind.
        _ => "Rule".to_owned(),
    }
}

/// Parses a duration typed in milliseconds (`250`, `250 ms`, `2 s`).
pub fn parse_ms(text: &str) -> Result<Duration, String> {
    let t = text.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(n) = t.strip_suffix("ms") {
        (n.trim(), 1)
    } else if let Some(n) = t.strip_suffix('s') {
        (n.trim(), 1000)
    } else {
        (t.as_str(), 1)
    };
    let n: u64 = num
        .parse()
        .map_err(|_| format!("Not a number of milliseconds: {}", text.trim()))?;
    n.checked_mul(mult)
        .map(Duration::from_millis)
        .ok_or_else(|| "Too long".to_owned())
}

/// A duration as `250 ms` or `30 s`.
pub fn ms_label(d: Duration) -> String {
    let ms = d.as_millis();
    if ms >= 1000 && ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> SetSetup {
        SetSetup {
            items: (0..n).map(|i| i.to_string().into_bytes()).collect(),
            ..SetSetup::default()
        }
    }

    #[test]
    fn estimate_follows_the_attack_type() {
        let mut s = AttackSetup {
            sets: vec![list(3), list(4)],
            ..AttackSetup::default()
        };
        assert_eq!(s.estimate(0), Estimate::NoPoints);
        assert_eq!(s.estimate(2), Estimate::Exact(6), "single: 3 × 2 points");
        s.attack_type = AttackType::Mirror;
        assert_eq!(s.estimate(2), Estimate::Exact(3));
        s.attack_type = AttackType::Paired;
        assert_eq!(s.estimate(2), Estimate::Exact(3));
        s.attack_type = AttackType::Combinations;
        assert_eq!(s.estimate(2), Estimate::Exact(12));
        s.sets[1].kind = SetKind::Wordlist;
        assert_eq!(s.estimate(2), Estimate::Unknown);
        s.sets[1].kind = SetKind::CaseModification;
        assert_eq!(s.estimate(2), Estimate::AtMost(36), "4 items × 3 modes");
    }

    #[test]
    fn list_counts_match_core_without_copying() {
        let mut s = SetSetup {
            items: vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec()],
            ..SetSetup::default()
        };
        for kind in [SetKind::SimpleList, SetKind::CaseModification] {
            s.kind = kind;
            assert_eq!(s.count(), s.payload_set().count(), "{kind:?}");
            assert_eq!(s.problem(), None, "{kind:?}");
        }
    }

    #[test]
    fn estimate_saturates_instead_of_overflowing() {
        let big = SetSetup {
            kind: SetKind::Numbers,
            numbers: NumberRange::new(i64::MIN, i64::MAX),
            ..SetSetup::default()
        };
        let s = AttackSetup {
            attack_type: AttackType::Combinations,
            sets: vec![big.clone(), big],
            ..AttackSetup::default()
        };
        assert_eq!(s.estimate(2), Estimate::TooMany);
    }

    #[test]
    fn ensure_sets_grows_but_never_shrinks() {
        let mut s = AttackSetup {
            attack_type: AttackType::Paired,
            ..AttackSetup::default()
        };
        s.ensure_sets(3);
        assert_eq!(s.sets.len(), 3);
        s.ensure_sets(1);
        assert_eq!(s.sets.len(), 3);
        assert_eq!(s.used_sets(1).len(), 1);
    }

    #[test]
    fn problems_are_explained() {
        assert_eq!(
            SetSetup::default().problem().as_deref(),
            Some("The list is empty")
        );
        let mut w = SetSetup {
            kind: SetKind::Wordlist,
            ..SetSetup::default()
        };
        assert_eq!(w.problem().as_deref(), Some("Set the wordlist file"));
        w.path = "/dev/zero".into();
        w.file = FileCheck::Bad("not a regular file".into());
        assert_eq!(w.problem().as_deref(), Some("Wordlist: not a regular file"));
        let mut n = SetSetup {
            kind: SetKind::Numbers,
            ..SetSetup::default()
        };
        n.numbers.step = 0;
        assert!(n.problem().is_some());
    }

    #[test]
    fn rules_parse_and_label() {
        let r = RuleKind::Replace.rule("a+ => b");
        assert!(matches!(&r, Ok(ProcessingRule::MatchReplace { pattern, .. }) if pattern == "a+"));
        assert!(RuleKind::Replace.rule("a+").is_err());
        assert!(RuleKind::Skip.rule("").is_err());
        let Ok(rule) = RuleKind::Sha256.rule("") else {
            panic!("sha256 rule");
        };
        assert_eq!(rule_label(&rule), "SHA-256 hash");
        let Ok(rule) = RuleKind::Prefix.rule("'") else {
            panic!("prefix rule");
        };
        assert_eq!(rule_label(&rule), "Add prefix \"'\"");
    }

    #[test]
    fn a_cast_config_round_trips_through_the_setup() {
        let set = PayloadSetConfig {
            set: PayloadSet::Bytes(ByteRange::all()),
            processing: vec![ProcessingRule::Transform(Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            })],
        };
        let s = SetSetup::from_config(&set).unwrap();
        assert_eq!(s.kind, SetKind::Bytes);
        assert_eq!(s.count(), PayloadCount::Exact(256));
        assert_eq!(s.problem(), None);
        assert!(matches!(s.payload_set(), PayloadSet::Bytes(r) if r == ByteRange::all()));
        assert_eq!(s.rules.len(), 1);
        assert_eq!(rule_label(&s.rules[0]), "URL-encode payload (rule)");
        // Not offered by the type picker.
        assert!(!SetKind::ALL.contains(&SetKind::Bytes));
        assert_eq!(SetKind::Bytes.label(), "Byte range");
        let list = SetSetup::from_config(&PayloadSet::list(["a"]).into()).unwrap();
        assert_eq!(list.kind, SetKind::SimpleList);
        assert_eq!(
            rule_label(&ProcessingRule::Transform(Transform::Sha512)),
            "SHA-512"
        );
    }

    #[test]
    fn durations_parse() {
        assert_eq!(parse_ms("250"), Ok(Duration::from_millis(250)));
        assert_eq!(parse_ms("2 s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_ms(" 40ms "), Ok(Duration::from_millis(40)));
        assert!(parse_ms("soon").is_err());
        assert!(parse_ms(&format!("{}s", u64::MAX)).is_err());
        assert_eq!(ms_label(Duration::from_secs(30)), "30 s");
        assert_eq!(ms_label(Duration::from_millis(1500)), "1500 ms");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(cycle(&[1, 2, 3], 1, -1), 3);
    }
}
