//! `extract-emails`: mail addresses in the input (CyberChef's "Extract
//! email addresses").
//!
//! The pattern is CyberChef's ([`super::patterns::email`]): it has no
//! look-around, so it is the same expression in this crate's syntax and the
//! first alternative that fits is chosen in the same order. One difference
//! follows from reading bytes: CyberChef decodes the input first, so a byte
//! that is not UTF-8 becomes U+FFFD, which its pattern accepts in an
//! address; here such a byte ends the address.

use serde_json::Value;

use super::common::{listing, Order, PatternList, DISPLAY_TOTAL, SORT, UNIQUE};
use super::patterns;
use crate::ops::{ArgSpec, Args, ArgsError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[DISPLAY_TOTAL, SORT, UNIQUE];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "extract-emails",
    title: "Extract email addresses",
    group: OpGroup::Extract,
    help: "Mail addresses, one per line",
    description: "Lists the mail addresses in the input: a local part (dot-separated words, or a quoted string without spaces), @, and a dotted domain or an IPv4 address in square brackets. Letters outside ASCII are accepted up to U+FFFF, so internationalised addresses are found. The input is read as bytes: a byte that is not UTF-8 ends an address.",
    names: &["Extract email addresses"],
    keywords: &["mail", "e-mail", "address", "ioc"],
    args: ARGS,
    build,
    summary: None,
};

/// The shortest address: `a@b.c`.
const MIN_RESULT: usize = 5;

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    Ok(Box::new(PatternList::new(
        SPEC.id,
        &patterns::email("A-Za-z"),
        listing(&args, Order::Text),
        MIN_RESULT,
    )?))
}
