//! Payload processing (checklist F5): an ordered rule list run on every
//! payload before it is encoded for its insertion point.
//!
//! Rules (payload processing): add a prefix or suffix, regex
//! match/replace, a Transmuter [`Transform`] (encode, decode or hash; the same
//! transforms as the Transmuter tab), skip-if-matches, and an extension hook
//! ([`PayloadProcessor`]). Rules run in order on the output of the previous
//! rule; a skip stops processing and the request is not sent.
//!
//! Context encoding (the characters to percent-encode) is not a rule: it
//! belongs to the insertion point ([`crate::insertion::Encoding`]) and is
//! applied after processing.

use std::fmt;
use std::sync::Arc;

use regex::bytes::{Regex, RegexBuilder};

use super::ordinal;
use crate::ops::OpRegistry;
use crate::recipe::{BuiltRecipe, Profile, Recipe, RunFailure, RunLimits};
use crate::scanner::RecipeResolver;
use crate::transmuter::{DecodeError, Transform};

/// Most bytes a recipe rule's output may grow to (as a check's recipe).
const RECIPE_OUTPUT_CAP: usize = 1 << 20;

/// Size limit for compiled processing and grep regexes (bytes of program).
pub const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// What an extension processor decided for one payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessorOutcome {
    /// Continue with this payload.
    Use(Vec<u8>),
    /// Do not send a request for this payload.
    Skip,
}

/// The payload as seen by a [`PayloadProcessor`].
#[derive(Debug, Clone, Copy)]
pub struct PayloadContext<'a> {
    /// The payload after the previous rules.
    pub current: &'a [u8],
    /// The payload as generated, before any rule.
    pub original: &'a [u8],
    /// The base value of the insertion point it is destined for.
    pub base_value: &'a [u8],
}

/// An extension-provided processing step.
pub trait PayloadProcessor: Send + Sync + fmt::Debug {
    /// Name shown in the rule list.
    fn name(&self) -> &str;
    /// Processes one payload. Must not block for long: it runs on the
    /// attack's payload thread, ahead of the senders.
    fn process(&self, payload: PayloadContext<'_>) -> Result<ProcessorOutcome, String>;
}

/// One processing rule (configuration form).
#[derive(Clone)]
#[non_exhaustive]
pub enum ProcessingRule {
    /// Prepend these bytes.
    AddPrefix(Vec<u8>),
    /// Append these bytes.
    AddSuffix(Vec<u8>),
    /// Replace every match of `pattern` with `replacement` (`$1`, `${name}`
    /// expand capture groups).
    MatchReplace {
        /// Regular expression, matched against the raw payload bytes.
        pattern: String,
        /// Replacement with group references.
        replacement: Vec<u8>,
        /// Match case-insensitively.
        case_insensitive: bool,
    },
    /// Apply a Transmuter transform (encode, decode or hash).
    Transform(Transform),
    /// Skip the payload if `pattern` matches anywhere in it.
    SkipIfMatches {
        /// Regular expression.
        pattern: String,
        /// Match case-insensitively.
        case_insensitive: bool,
    },
    /// An extension's processor.
    Extension(Arc<dyn PayloadProcessor>),
    /// A saved Transmuter recipe, named by its library name and built with
    /// [`Profile::Payload`] when the rules compile (TX-T9).
    Recipe(RecipeRule),
}

/// A processing rule's saved recipe: the library name it was configured
/// with and, once [`resolve_recipes`] has read the library, the recipe.
/// A rule never resolved does not compile, so a recipe renamed or deleted
/// since the rule was written is an error at use, never a silent no-op.
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeRule {
    /// The library name (file stem, `prefs-dark`).
    pub name: String,
    /// The recipe as resolved (`None` until [`resolve_recipes`] ran).
    pub recipe: Option<Recipe>,
}

impl RecipeRule {
    /// A rule naming the library recipe `name`, not yet resolved.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            recipe: None,
        }
    }
}

/// Reads every [`ProcessingRule::Recipe`] of `rules` from `resolver` (the
/// recipe library), so the rules compile. Fails with the first rule whose
/// recipe cannot be resolved, naming it.
pub fn resolve_recipes(
    rules: &mut [ProcessingRule],
    resolver: &dyn RecipeResolver,
) -> Result<(), ProcessingError> {
    for (rule, r) in rules.iter_mut().enumerate() {
        if let ProcessingRule::Recipe(r) = r {
            let recipe = resolver
                .resolve(&r.name)
                .map_err(|message| ProcessingError::Recipe {
                    rule,
                    name: r.name.clone(),
                    message,
                })?;
            r.recipe = Some(recipe);
        }
    }
    Ok(())
}

impl fmt::Debug for ProcessingRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddPrefix(p) => f
                .debug_tuple("AddPrefix")
                .field(&String::from_utf8_lossy(p))
                .finish(),
            Self::AddSuffix(s) => f
                .debug_tuple("AddSuffix")
                .field(&String::from_utf8_lossy(s))
                .finish(),
            Self::MatchReplace {
                pattern,
                replacement,
                case_insensitive,
            } => f
                .debug_struct("MatchReplace")
                .field("pattern", pattern)
                .field("replacement", &String::from_utf8_lossy(replacement))
                .field("case_insensitive", case_insensitive)
                .finish(),
            Self::Transform(t) => f.debug_tuple("Transform").field(t).finish(),
            Self::SkipIfMatches {
                pattern,
                case_insensitive,
            } => f
                .debug_struct("SkipIfMatches")
                .field("pattern", pattern)
                .field("case_insensitive", case_insensitive)
                .finish(),
            Self::Extension(p) => f.debug_tuple("Extension").field(&p.name()).finish(),
            Self::Recipe(r) => f.debug_tuple("Recipe").field(&r.name).finish(),
        }
    }
}

/// Why processing a payload (or compiling the rules) failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProcessingError {
    /// A rule's regex does not compile (or is too large).
    #[error("rule {}: invalid regex: {message}", ordinal(.rule))]
    BadRegex {
        /// 0-based rule index.
        rule: usize,
        /// The regex error.
        message: String,
    },
    /// A decode transform rejected the payload.
    #[error("rule {} ({transform}): {source}", ordinal(.rule))]
    Decode {
        /// 0-based rule index.
        rule: usize,
        /// The transform.
        transform: Transform,
        /// Why it failed.
        #[source]
        source: DecodeError,
    },
    /// An extension processor failed.
    #[error("rule {} ({name}): {message}", ordinal(.rule))]
    Extension {
        /// 0-based rule index.
        rule: usize,
        /// Processor name.
        name: String,
        /// Its error.
        message: String,
    },
    /// A recipe rule's recipe could not be resolved, or `Profile::Payload`
    /// refuses it (the message names the step).
    #[error("rule {} (recipe {name}): {message}", ordinal(.rule))]
    Recipe {
        /// 0-based rule index.
        rule: usize,
        /// The library name.
        name: String,
        /// Why.
        message: String,
    },
    /// A recipe rule's recipe failed on this payload (it is not sent).
    #[error("rule {} (recipe {name}): {message}", ordinal(.rule))]
    RecipeFailed {
        /// 0-based rule index.
        rule: usize,
        /// The library name.
        name: String,
        /// Why (the failing step).
        message: String,
    },
}

/// Result of processing one payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Processed {
    /// Send this payload.
    Use(Vec<u8>),
    /// Do not send (a skip rule matched or an extension said so).
    Skip,
}

#[derive(Debug, Clone)]
enum Compiled {
    Prefix(Vec<u8>),
    Suffix(Vec<u8>),
    Replace(Regex, Vec<u8>),
    Transform(Transform),
    Skip(Regex),
    Extension(Arc<dyn PayloadProcessor>),
    Recipe(String, Arc<BuiltRecipe>),
}

/// A compiled rule list. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct Processor {
    rules: Arc<Vec<Compiled>>,
}

/// Compiles `pattern` with the shared size limit.
pub(crate) fn compile(pattern: &str, case_insensitive: bool) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
}

impl Processor {
    /// Compiles `rules` (regexes are checked here, not per payload).
    pub fn new(rules: &[ProcessingRule]) -> Result<Self, ProcessingError> {
        let bad = |rule, e: regex::Error| ProcessingError::BadRegex {
            rule,
            message: e.to_string(),
        };
        let mut out = Vec::with_capacity(rules.len());
        for (i, r) in rules.iter().enumerate() {
            out.push(match r {
                ProcessingRule::AddPrefix(p) => Compiled::Prefix(p.clone()),
                ProcessingRule::AddSuffix(s) => Compiled::Suffix(s.clone()),
                ProcessingRule::MatchReplace {
                    pattern,
                    replacement,
                    case_insensitive,
                } => Compiled::Replace(
                    compile(pattern, *case_insensitive).map_err(|e| bad(i, e))?,
                    replacement.clone(),
                ),
                ProcessingRule::Transform(t) => Compiled::Transform(*t),
                ProcessingRule::SkipIfMatches {
                    pattern,
                    case_insensitive,
                } => Compiled::Skip(compile(pattern, *case_insensitive).map_err(|e| bad(i, e))?),
                ProcessingRule::Extension(p) => Compiled::Extension(p.clone()),
                ProcessingRule::Recipe(r) => {
                    let refused = |message: String| ProcessingError::Recipe {
                        rule: i,
                        name: r.name.clone(),
                        message,
                    };
                    let recipe = r
                        .recipe
                        .as_ref()
                        .ok_or_else(|| refused("not read from the library".to_owned()))?;
                    let built = recipe
                        .build(&OpRegistry::installed(), Profile::Payload)
                        .map_err(|e| refused(e.first().to_string()))?;
                    Compiled::Recipe(r.name.clone(), Arc::new(built))
                }
            });
        }
        Ok(Self {
            rules: Arc::new(out),
        })
    }

    /// True if there are no rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Runs the rules on `payload`, destined for a point whose base value
    /// is `base_value`.
    pub fn process(&self, payload: &[u8], base_value: &[u8]) -> Result<Processed, ProcessingError> {
        let mut cur = payload.to_vec();
        for (rule, r) in self.rules.iter().enumerate() {
            cur = match r {
                Compiled::Prefix(p) => {
                    let mut v = p.clone();
                    v.extend_from_slice(&cur);
                    v
                }
                Compiled::Suffix(s) => {
                    cur.extend_from_slice(s);
                    cur
                }
                Compiled::Replace(re, with) => re.replace_all(&cur, with.as_slice()).into_owned(),
                Compiled::Transform(t) => {
                    t.apply(&cur).map_err(|source| ProcessingError::Decode {
                        rule,
                        transform: *t,
                        source,
                    })?
                }
                Compiled::Skip(re) => {
                    if re.is_match(&cur) {
                        return Ok(Processed::Skip);
                    }
                    cur
                }
                Compiled::Extension(p) => {
                    let ctx = PayloadContext {
                        current: &cur,
                        original: payload,
                        base_value,
                    };
                    match p
                        .process(ctx)
                        .map_err(|message| ProcessingError::Extension {
                            rule,
                            name: p.name().to_owned(),
                            message,
                        })? {
                        ProcessorOutcome::Use(v) => v,
                        ProcessorOutcome::Skip => return Ok(Processed::Skip),
                    }
                }
                // Never a half-transformed payload: a failed run yields no
                // bytes, and the caller does not send this one.
                Compiled::Recipe(name, built) => {
                    let out = built.run(&cur, &RunLimits::with_max_output(RECIPE_OUTPUT_CAP));
                    if !out.status.is_complete() {
                        return Err(ProcessingError::RecipeFailed {
                            rule,
                            name: name.clone(),
                            message: RunFailure(out.status).to_string(),
                        });
                    }
                    out.output
                }
            };
        }
        Ok(Processed::Use(cur))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::transmuter::{Base64Variant, UrlEncodeMode};

    fn run(rules: &[ProcessingRule], p: &str) -> Processed {
        Processor::new(rules)
            .unwrap()
            .process(p.as_bytes(), b"base")
            .unwrap()
    }

    fn used(s: &str) -> Processed {
        Processed::Use(s.as_bytes().to_vec())
    }

    #[test]
    fn rules_apply_in_order() {
        let rules = [
            ProcessingRule::AddPrefix(b"<".to_vec()),
            ProcessingRule::AddSuffix(b">".to_vec()),
            ProcessingRule::MatchReplace {
                pattern: "a(b+)".into(),
                replacement: b"[$1]".to_vec(),
                case_insensitive: true,
            },
            ProcessingRule::Transform(Transform::Base64Encode {
                variant: Base64Variant::Standard,
            }),
        ];
        assert_eq!(run(&rules, "xABbx"), used("PHhbQmJdeD4="));
        assert_eq!(run(&[], "same"), used("same"));
    }

    #[test]
    fn hash_and_url_encode_transforms() {
        let md5 = [ProcessingRule::Transform(Transform::Md5)];
        assert_eq!(run(&md5, "abc"), used("900150983cd24fb0d6963f7d28e17f72"));
        let url = [ProcessingRule::Transform(Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars,
        })];
        assert_eq!(run(&url, "a"), used("%61"));
    }

    #[test]
    fn skip_if_matches_stops_processing() {
        let rules = [
            ProcessingRule::SkipIfMatches {
                pattern: "^admin$".into(),
                case_insensitive: true,
            },
            ProcessingRule::AddSuffix(b"!".to_vec()),
        ];
        assert_eq!(run(&rules, "ADMIN"), Processed::Skip);
        assert_eq!(run(&rules, "user"), used("user!"));
    }

    #[test]
    fn decode_failures_and_bad_regexes_are_typed() {
        let p = Processor::new(&[ProcessingRule::Transform(Transform::HexDecode)]).unwrap();
        assert!(matches!(
            p.process(b"zz", b""),
            Err(ProcessingError::Decode { rule: 0, .. })
        ));
        let bad = Processor::new(&[
            ProcessingRule::AddPrefix(vec![]),
            ProcessingRule::SkipIfMatches {
                pattern: "(".into(),
                case_insensitive: false,
            },
        ]);
        assert!(matches!(
            bad,
            Err(ProcessingError::BadRegex { rule: 1, .. })
        ));
        let huge = Processor::new(&[ProcessingRule::SkipIfMatches {
            pattern: "\\w{1000}{1000}".into(),
            case_insensitive: false,
        }]);
        assert!(huge.is_err());
    }

    #[derive(Debug)]
    struct Upper;

    impl PayloadProcessor for Upper {
        fn name(&self) -> &str {
            "upper"
        }
        fn process(&self, p: PayloadContext<'_>) -> Result<ProcessorOutcome, String> {
            if p.current == b"skip" {
                return Ok(ProcessorOutcome::Skip);
            }
            if p.current == b"fail" {
                return Err("nope".into());
            }
            let mut v = p.current.to_ascii_uppercase();
            v.extend_from_slice(b"/");
            v.extend_from_slice(p.original);
            v.extend_from_slice(b"/");
            v.extend_from_slice(p.base_value);
            Ok(ProcessorOutcome::Use(v))
        }
    }

    #[test]
    fn extension_hook_sees_context_and_can_skip() {
        let rules = [
            ProcessingRule::AddSuffix(b"x".to_vec()),
            ProcessingRule::Extension(Arc::new(Upper)),
        ];
        assert_eq!(run(&rules, "ab"), used("ABX/ab/base"));
        let only = [ProcessingRule::Extension(Arc::new(Upper))];
        assert_eq!(run(&only, "skip"), Processed::Skip);
        assert!(matches!(
            Processor::new(&only).unwrap().process(b"fail", b""),
            Err(ProcessingError::Extension { .. })
        ));
    }

    struct Library(Vec<Recipe>);
    impl RecipeResolver for Library {
        fn resolve(&self, name: &str) -> Result<Recipe, String> {
            self.0
                .iter()
                .find(|r| r.name == name)
                .cloned()
                .ok_or_else(|| crate::recipe::missing_reference(name))
        }
    }

    fn hex_decode() -> Recipe {
        let mut r = Recipe::new("hexdec");
        r.operations
            .push(crate::recipe::RecipeOp::new("upper-case"));
        r.operations
            .push(crate::recipe::RecipeOp::new("hex-decode"));
        r
    }

    /// TX-T9: a recipe rule runs the saved recipe; a payload it fails on
    /// is an error for that payload alone (the runner does not send it),
    /// never half-transformed bytes.
    #[test]
    fn a_recipe_rule_fails_only_the_payload_it_cannot_transform() {
        let mut rules = vec![
            ProcessingRule::AddSuffix(b"6b".to_vec()),
            ProcessingRule::Recipe(RecipeRule::named("hexdec")),
        ];
        resolve_recipes(&mut rules, &Library(vec![hex_decode()])).unwrap();
        let p = Processor::new(&rules).unwrap();
        assert_eq!(p.process(b"6a", b"").unwrap(), used("jk"));
        let err = p.process(b"zz", b"").unwrap_err();
        assert!(
            matches!(&err, ProcessingError::RecipeFailed { rule: 1, name, .. } if name == "hexdec"),
            "{err:?}"
        );
        assert!(err.to_string().contains("step 2 (Hex decode)"), "{err}");
        assert_eq!(p.process(b"6c", b"").unwrap(), used("lk"));
    }

    /// TX-T9: `Profile::Payload` refuses a loop (or key derivation) when the
    /// rules compile, before any payload, naming the step.
    #[test]
    fn a_recipe_rule_with_a_loop_is_refused_naming_the_step() {
        let mut looping = Recipe::new("loop");
        looping.operations.push(crate::recipe::RecipeOp::new("md5"));
        looping
            .operations
            .push(crate::recipe::RecipeOp::new("jump"));
        let mut rules = vec![ProcessingRule::Recipe(RecipeRule::named("loop"))];
        resolve_recipes(&mut rules, &Library(vec![looping])).unwrap();
        let err = Processor::new(&rules).unwrap_err();
        let text = err.to_string();
        assert!(text.starts_with("rule 1 (recipe loop): step 2"), "{text}");
        assert!(text.contains("loops are not allowed"), "{text}");
    }

    /// TX-T9 review U1: every Ritual message numbers sets and rules from 1.
    #[test]
    fn messages_number_sets_and_rules_from_one() {
        let bad = Processor::new(&[
            ProcessingRule::AddPrefix(vec![]),
            ProcessingRule::SkipIfMatches {
                pattern: "(".into(),
                case_insensitive: false,
            },
        ])
        .unwrap_err();
        assert!(
            bad.to_string().starts_with("rule 2: invalid regex"),
            "{bad}"
        );
        let e = crate::ritual::AttackError::Processing {
            set: 0,
            source: bad,
        };
        assert!(e.to_string().starts_with("payload set 1: rule 2:"), "{e}");
        let p = Processor::new(&[ProcessingRule::Transform(Transform::HexDecode)]).unwrap();
        let e = p.process(b"zz", b"").unwrap_err();
        assert!(e.to_string().starts_with("rule 1 ("), "{e}");
        assert_eq!(crate::ritual::ordinal(&0), 1);
    }

    /// TX-T9: a rule naming a recipe that was renamed or deleted is an
    /// error at use, never a silent no-op; an unresolved rule never
    /// compiles.
    #[test]
    fn a_recipe_rule_whose_recipe_is_gone_is_a_clear_error() {
        let mut rules = vec![ProcessingRule::Recipe(RecipeRule::named("gone"))];
        let err = resolve_recipes(&mut rules, &Library(Vec::new())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "rule 1 (recipe gone): no saved recipe \"gone\" in the library (renamed or deleted?)"
        );
        assert!(matches!(
            Processor::new(&rules),
            Err(ProcessingError::Recipe { rule: 0, .. })
        ));
    }
}
