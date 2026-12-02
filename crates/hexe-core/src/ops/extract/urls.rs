//! `extract-urls`: URLs in the input (CyberChef's "Extract URLs").
//!
//! The pattern is CyberChef's ([`super::patterns::url`]): a scheme and
//! `://`, a dotted host, an optional port and an optional path. It has no
//! look-around, so it is the same expression in this crate's syntax, with
//! JavaScript's ASCII `\w` and `\d` and its `\s` written out. A path may
//! hold any character but `.!,?"<>[]{}`, white space and U+007F to U+00FF;
//! `.!,?` are allowed inside a path, not at its end. One difference follows
//! from reading bytes: a byte that is not UTF-8 ends a URL here, where
//! CyberChef decodes it to U+FFFD and goes on.

use serde_json::Value;

use super::common::{listing, Order, PatternList, DISPLAY_TOTAL, SORT, UNIQUE};
use super::patterns;
use crate::ops::{ArgSpec, Args, ArgsError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[DISPLAY_TOTAL, SORT, UNIQUE];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "extract-urls",
    title: "Extract URLs",
    group: OpGroup::Extract,
    help: "URLs with a scheme, one per line",
    description: "Lists the URLs in the input. The scheme (http, ftp, ...) and :// are required, or there would be far too many false positives; the host is dotted names of ASCII letters, digits, _ and -; a port and a path may follow. Punctuation (. ! , ?) at the end of a URL is left out. The input is read as bytes: a byte that is not UTF-8 ends a URL.",
    names: &["Extract URLs"],
    keywords: &["url", "uri", "link", "http", "ioc"],
    args: ARGS,
    build,
    summary: None,
};

/// The shortest URL: `a://b.c`.
const MIN_RESULT: usize = 7;

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    Ok(Box::new(PatternList::new(
        SPEC.id,
        &patterns::url(false),
        listing(&args, Order::Text),
        MIN_RESULT,
    )?))
}
