//! `regex`: search the input with a pattern and list what it finds
//! (CyberChef's "Regular expression").
//!
//! - The engine is `regex::bytes`: linear time, no look-around and no
//!   back-references. A pattern that does not compile, or is too large once
//!   compiled, is refused when the step is built, with the byte offset in
//!   the pattern.
//! - A preset is one of HEXE's own patterns ([`super::patterns`] and the
//!   table here); the Pattern field is then not read. The presets keep
//!   CyberChef's capture groups. Two differ from CyberChef's text because it
//!   uses look-ahead there: `IPv6 address` is HEXE's own pattern, and
//!   `Domain` does not limit a label to 63 characters (`extract-domains`
//!   does).
//! - Output: CyberChef's default, *Highlight matches*, is HTML. HEXE has no
//!   HTML output, so `highlight` returns the input as it is (with the total
//!   line when asked): which bytes match is for a view to show. The three
//!   list formats are CyberChef's, with one difference: a group that took no
//!   part in a match is an empty line here, where CyberChef prints
//!   `undefined`.
//! - Like CyberChef, an empty pattern, `^` and `$` pass the input through.
//! - Matches are walked as JavaScript does: after an empty match the search
//!   moves on by one character, so `a*` on `baaa` lists three results.

use regex::bytes::Regex;
use serde_json::Value;

use super::common::{compile, scan_work, with_total, Flags, Ticker, DISPLAY_TOTAL};
use super::patterns;
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Capped, Choice, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation, MAX_PATTERN,
};

/// The warning shown while the pattern is empty (or only `^` or `$`).
const PATTERN_IS_EMPTY: &str = "Pattern is empty";

const PRESETS: &[Choice] = &[
    Choice {
        value: "user_defined",
        label: "User defined",
    },
    Choice {
        value: "ipv4",
        label: "IPv4 address",
    },
    Choice {
        value: "ipv6",
        label: "IPv6 address",
    },
    Choice {
        value: "email",
        label: "Email address",
    },
    Choice {
        value: "url",
        label: "URL",
    },
    Choice {
        value: "domain",
        label: "Domain",
    },
    Choice {
        value: "windows_path",
        label: "Windows file path",
    },
    Choice {
        value: "unix_path",
        label: "UNIX file path",
    },
    Choice {
        value: "mac",
        label: "MAC address",
    },
    Choice {
        value: "uuid",
        label: "UUID",
    },
    Choice {
        value: "date_ymd",
        label: "Date (yyyy-mm-dd)",
    },
    Choice {
        value: "date_dmy",
        label: "Date (dd/mm/yyyy)",
    },
    Choice {
        value: "date_mdy",
        label: "Date (mm/dd/yyyy)",
    },
    Choice {
        value: "strings",
        label: "Strings",
    },
];

const OUTPUTS: &[Choice] = &[
    Choice {
        value: "highlight",
        label: "Highlight matches",
    },
    Choice {
        value: "list_matches",
        label: "List matches",
    },
    Choice {
        value: "list_groups",
        label: "List capture groups",
    },
    Choice {
        value: "list_matches_groups",
        label: "List matches with capture groups",
    },
];

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "preset",
        label: "Built in regexes",
        help: "A built-in pattern; anything but User defined is used instead of Pattern",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: PRESETS,
            default: "user_defined",
        },
    },
    ArgSpec {
        key: "pattern",
        label: "Pattern",
        help: "Your own pattern (no look-around, no back-references)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_PATTERN,
            default: "",
        },
    },
    ArgSpec {
        key: "case_insensitive",
        label: "Case insensitive",
        help: "Letters match either case",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "multiline",
        label: "^ and $ match at newlines",
        help: "^ and $ match at the start and end of every line, not only of the input",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "dot_all",
        label: "Dot matches all",
        help: ". also matches a line break",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "unicode",
        label: "Unicode",
        help: "On: \\w \\d \\s \\b and classes follow Unicode, . is one character. Off (CyberChef's default): ASCII, . is one byte",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    DISPLAY_TOTAL,
    ArgSpec {
        key: "output",
        label: "Output format",
        help: "Highlight returns the input unchanged: HEXE has no HTML output",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: OUTPUTS,
            default: "list_matches",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "regex",
    title: "Regular expression",
    group: OpGroup::Extract,
    help: "List the matches or capture groups of a pattern",
    description: "Searches the input with a regular expression (linear-time dialect: no look-around, no back-references) or one of the built-in patterns, and lists the matches, the capture groups, or both, one per line. A group that took no part in a match is an empty line. Highlight matches, which CyberChef renders as HTML, returns the input unchanged here (with the total line when asked): HEXE has no HTML output. An empty pattern, ^ and $ pass the input through. The input is searched as bytes and need not be UTF-8: with Unicode on, bytes that are not UTF-8 match no class and no dot; with it off (the default, as in CyberChef), every byte can be matched (\\xFF). Unicode off keeps \\w, \\d and \\b ASCII as CyberChef does, but . is then one byte where CyberChef takes one UTF-16 unit: on text outside ASCII, turn Unicode on.",
    names: &["Regular expression"],
    keywords: &["regexp", "grep", "match", "capture", "groups", "pattern"],
    args: ARGS,
    build,
    summary: None,
};

/// The pattern of a preset (`None` for `user_defined` and unknown names).
/// Each is CyberChef's preset in this crate's syntax unless said otherwise;
/// `(?-u:…)` keeps `\d`, `\w` and `\b` ASCII as they are in JavaScript.
fn preset_pattern(preset: &str) -> Option<String> {
    Some(match preset {
        "ipv4" => r"(?-u:(?:(?:\d|[01]?\d\d|2[0-4]\d|25[0-5])\.){3}(?:25[0-5]|2[0-4]\d|[01]?\d\d|\d)(?:/\d{1,2})?)".to_owned(),
        // HEXE's own: CyberChef's needs look-ahead and back-references.
        "ipv6" => format!("(?-u:{})", patterns::ipv6(true)),
        "email" => patterns::email("a-z"),
        "url" => patterns::url(true),
        // CyberChef's look-ahead for a label of at most 63 characters is
        // left out.
        "domain" => r"(?-u:\b((xn--)?[a-z0-9]+(-[a-z0-9]+)*\.)+[a-z]{2,63}\b)".to_owned(),
        "windows_path" => r"(?-u:([A-Za-z]):\\((?:[A-Za-z\d][A-Za-z\d\- \x27_\(\)~]{0,61}\\?)*[A-Za-z\d][A-Za-z\d\- \x27_\(\)]{0,61})(\.[A-Za-z\d]{1,6})?)".to_owned(),
        "unix_path" => r"(?-u:(?:/[A-Za-z\d.][A-Za-z\d\-.]{0,61})+)".to_owned(),
        "mac" => r"(?-u:[A-Fa-f\d]{2}(?:[:-][A-Fa-f\d]{2}){5})".to_owned(),
        "uuid" => r"(?-u:[0-9a-fA-F]{8}\b-[0-9a-fA-F]{4}\b-[0-9a-fA-F]{4}\b-[0-9a-fA-F]{4}\b-[0-9a-fA-F]{12})".to_owned(),
        "date_ymd" => r"(?-u:((?:19|20)\d\d)[- /.](0[1-9]|1[012])[- /.](0[1-9]|[12][0-9]|3[01]))".to_owned(),
        "date_dmy" => r"(?-u:(0[1-9]|[12][0-9]|3[01])[- /.](0[1-9]|1[012])[- /.]((?:19|20)\d\d))".to_owned(),
        "date_mdy" => r"(?-u:(0[1-9]|1[012])[- /.](0[1-9]|[12][0-9]|3[01])[- /.]((?:19|20)\d\d))".to_owned(),
        "strings" => r#"(?-u:[A-Za-z\d/\-:.,_$%\x27"()<>= !\[\]{}@]{4,})"#.to_owned(),
        _ => return None,
    })
}

/// What the operation returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    /// The input, unchanged.
    Highlight,
    /// The matches (`matches`), their capture groups (`groups`), or both.
    List { matches: bool, groups: bool },
}

/// A built `regex` step.
#[derive(Debug)]
struct RegularExpression {
    /// `None` while the pattern is empty, `^` or `$` (pass-through).
    regex: Option<Regex>,
    output: Output,
    display_total: bool,
    /// After an empty match, move on by one UTF-8 character, not one byte.
    by_character: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    let output = match args.choice("output") {
        "highlight" => Output::Highlight,
        "list_groups" => Output::List {
            matches: false,
            groups: true,
        },
        "list_matches_groups" => Output::List {
            matches: true,
            groups: true,
        },
        _ => Output::List {
            matches: true,
            groups: false,
        },
    };
    let preset = preset_pattern(args.choice("preset"));
    // A preset sets its own classes: the Unicode switch is for a pattern a
    // person wrote.
    let unicode = preset.is_some() || args.flag("unicode");
    let (pattern, key) = match &preset {
        Some(p) => (p.as_str(), "preset"),
        None => (args.text("pattern"), "pattern"),
    };
    let flags = Flags {
        case_insensitive: args.flag("case_insensitive"),
        multiline: args.flag("multiline"),
        dot_all: args.flag("dot_all"),
        unicode,
    };
    let regex = if matches!(pattern, "" | "^" | "$") {
        None
    } else {
        Some(compile(pattern, flags, key)?)
    };
    Ok(Box::new(RegularExpression {
        regex,
        output,
        display_total: args.flag("display_total"),
        by_character: unicode,
    }))
}

impl RegularExpression {
    /// Where the search goes on after a match that ended at `end`.
    fn after(&self, input: &[u8], end: usize, empty: bool) -> usize {
        if !empty {
            return end;
        }
        let mut next = end.saturating_add(1);
        if self.by_character {
            while input.get(next).is_some_and(|b| b & 0xC0 == 0x80) {
                next += 1;
            }
        }
        next
    }

    /// Walks the matches as JavaScript's `exec` loop does and writes the
    /// list for them; returns how many there were.
    fn list(
        &self,
        regex: &Regex,
        input: &[u8],
        cx: &OpCx<'_>,
        (matches, groups): (bool, bool),
        out: &mut Capped,
    ) -> Result<usize, OpError> {
        let mut locations = regex.capture_locations();
        let mut ticker = Ticker::default();
        let mut count = 0usize;
        let mut pos = 0;
        while pos <= input.len() {
            ticker.at(pos, cx)?;
            let found = if groups {
                regex.captures_read_at(&mut locations, input, pos)
            } else {
                regex.find_at(input, pos)
            };
            let Some(m) = found else { break };
            count = count.saturating_add(1);
            if matches {
                out.push(m.as_bytes())?;
                out.push_byte(b'\n')?;
            }
            if groups {
                for i in 1..locations.len() {
                    if matches {
                        out.push(format!("  Group {i}: ").as_bytes())?;
                    }
                    if let Some((start, end)) = locations.get(i) {
                        out.push(input.get(start..end).unwrap_or_default())?;
                    }
                    out.push_byte(b'\n')?;
                }
            }
            pos = self.after(input, m.end(), m.is_empty());
        }
        Ok(count)
    }
}

/// `input` as the output, when it fits.
fn pass_through(input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
    if input.len() > limit {
        return Err(OpError::OutputTooLarge { limit });
    }
    Ok(input.to_vec())
}

impl Operation for RegularExpression {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let limit = cx.limit;
        let Some(regex) = &self.regex else {
            return pass_through(input, limit);
        };
        match self.output {
            Output::Highlight if !self.display_total => pass_through(input, limit),
            Output::Highlight => {
                if input.len() > limit {
                    return Err(OpError::OutputTooLarge { limit });
                }
                // Nothing is written: the cap of this buffer is never met.
                let mut none = Capped::new(0, 0);
                let count = self.list(regex, input, cx, (false, false), &mut none)?;
                with_total("Total found: ", count, input.to_vec(), limit)
            }
            Output::List { matches, groups } => {
                // CyberChef ends every line with a line break and then cuts
                // the last character off: one byte more than the cap is
                // allowed while the list is built.
                let room = limit.saturating_add(1);
                // An error names the step's cap, not the working one.
                let capped = |e| match e {
                    OpError::OutputTooLarge { .. } => OpError::OutputTooLarge { limit },
                    other => other,
                };
                let mut out = Capped::new(room, input.len().min(4096));
                let count = self
                    .list(regex, input, cx, (matches, groups), &mut out)
                    .map_err(capped)?;
                let mut body = out.into_inner();
                if self.display_total {
                    body = with_total("Total found: ", count, body, room).map_err(capped)?;
                }
                body.pop();
                crate::ops::check_len(body, limit)
            }
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        match &self.regex {
            Some(regex) => Cost {
                work: scan_work(regex.as_str().len(), 1, input_len),
                memory: 0,
            },
            None => Cost::linear(input_len),
        }
    }

    fn warning(&self) -> Option<&'static str> {
        self.regex.is_none().then_some(PATTERN_IS_EMPTY)
    }
}
