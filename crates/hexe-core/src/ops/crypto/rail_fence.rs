//! `rail-fence-encode` and `rail-fence-decode`: the rail fence (zigzag)
//! transposition cipher.
//!
//! A classical pen-and-paper cipher, written here from its definition and
//! CyberChef's description of its options: the text is written in a zigzag
//! over `rails` rows, starting `offset` places into the zigzag, and read off
//! row by row. Positions are UTF-8 characters, each moving as a whole, so
//! the output is UTF-8 again. Invalid UTF-8 is refused: moved byte by byte
//! it could join into characters, and decoding would then count different
//! positions than encoding did.

use serde_json::Value;

use super::{typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

/// The most rails (a fence with more rails than the text has characters is
/// refused when it runs).
const MAX_RAILS: i64 = 1 << 20;

/// The largest offset (it is used modulo one zigzag period).
const MAX_OFFSET: i64 = 1 << 30;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "rails",
        label: "Rails",
        help: "Rows of the zigzag, at least 2 and at most the text's length",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 2,
            max: MAX_RAILS,
            default: 2,
        },
    },
    ArgSpec {
        key: "offset",
        label: "Offset",
        help: "Places into the zigzag where the text starts",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_OFFSET,
            default: 0,
        },
    },
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "rail-fence-encode",
    title: "Rail fence encode",
    group: OpGroup::Crypto,
    help: "Encode with the rail fence (zigzag) transposition",
    description: "Writes the text in a zigzag down and up over `rails` rows, starting `offset` \
        places into the zigzag, and reads the rows off one after another. Every character \
        moves, spaces and punctuation included, and none changes. Characters are UTF-8 \
        characters, so input that is not valid UTF-8 fails with the offset of the first bad \
        byte. A text with fewer characters than rails is refused, as in CyberChef.",
    names: &["Rail Fence Cipher Encode"],
    keywords: &["rail fence", "zigzag", "transposition", "classical"],
    args: ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "rail-fence-decode",
    title: "Rail fence decode",
    group: OpGroup::Crypto,
    help: "Decode the rail fence (zigzag) transposition",
    description: "Inverts rail fence encode with the same `rails` and `offset`: the rows are \
        filled from the text in order and read back along the zigzag. Characters are UTF-8 \
        characters, so input that is not valid UTF-8 fails with the offset of the first bad \
        byte. A text with fewer characters than rails is refused, as in CyberChef.",
    names: &["Rail Fence Cipher Decode"],
    keywords: &["rail fence", "zigzag", "transposition", "classical"],
    args: ARGS,
    build: build_decode,
    summary: None,
};

/// A built `rail-fence-encode` or `rail-fence-decode`.
#[derive(Debug, Clone, Copy)]
struct RailFence {
    rails: usize,
    offset: usize,
    decode: bool,
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, false)
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, true)
}

fn build(args: &Value, decode: bool) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    // Both are within their argument's non-negative range.
    let rails = usize::try_from(args.int("rails")).unwrap_or(2);
    let offset = usize::try_from(args.int("offset")).unwrap_or(0);
    Ok(Box::new(RailFence {
        rails,
        offset,
        decode,
    }))
}

/// Where each UTF-8 character of `input` starts, and the input's length
/// after the last; invalid UTF-8 is refused.
fn char_starts(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<usize>, OpError> {
    let text = std::str::from_utf8(input).map_err(|e| OpError::NotUtf8 {
        offset: e.valid_up_to(),
    })?;
    let mut starts = Vec::with_capacity(input.len() + 1);
    for (i, (at, _)) in text.char_indices().enumerate() {
        if i % CHECK_EVERY == 0 {
            cx.check()?;
        }
        starts.push(at);
    }
    starts.push(input.len());
    Ok(starts)
}

impl RailFence {
    /// Calls `f` with every position `0..n` in the order the fence is read:
    /// rail by rail, left to right along each rail.
    fn for_each_in_rail_order(
        &self,
        n: usize,
        cx: &OpCx<'_>,
        mut f: impl FnMut(usize),
    ) -> Result<(), OpError> {
        // One zigzag period: down `rails - 1` rows and up again.
        let cycle = (self.rails - 1) * 2;
        let o = self.offset % cycle;
        let mut done = 0;
        for rail in 0..self.rails {
            // Position x is on `rail` when (x + offset) mod cycle is `rail`
            // on the way down or `cycle - rail` on the way up.
            let down = (rail + cycle - o) % cycle;
            let up = ((cycle - rail) % cycle + cycle - o) % cycle;
            // The top and bottom rails meet the zigzag once a period, the
            // others twice.
            let (first, second) = (down.min(up), down.max(up));
            let per_period = if first == second { 1 } else { 2 };
            let mut base = 0;
            while base < n {
                for x in [base + first, base + second].into_iter().take(per_period) {
                    if x < n {
                        f(x);
                        done += 1;
                        if done % CHECK_EVERY == 0 {
                            cx.check()?;
                        }
                    }
                }
                base += cycle;
            }
        }
        Ok(())
    }
}

impl Operation for RailFence {
    fn id(&self) -> &str {
        if self.decode {
            DECODE.id
        } else {
            ENCODE.id
        }
    }

    /// One pass over the input, holding the start of every character (and,
    /// to decode, where each goes).
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(2),
            memory: u64::try_from(input_len)
                .unwrap_or(u64::MAX)
                .saturating_add(1)
                .saturating_mul(16),
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        // The output is a permutation of the input.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let starts = char_starts(input, cx)?;
        let n = starts.len() - 1;
        if self.rails > n {
            return Err(OpError::Invalid {
                offset: input.len(),
                message: format!(
                    "the text has {n} characters, fewer than the {} rails; it ends",
                    self.rails
                ),
            });
        }
        let unit = |i: usize| -> &[u8] {
            match (starts.get(i), starts.get(i + 1)) {
                (Some(&a), Some(&b)) => input.get(a..b).unwrap_or_default(),
                _ => &[],
            }
        };
        let mut out = Vec::with_capacity(input.len());
        if self.decode {
            // The j-th character of the cipher text goes to the j-th
            // position in rail order.
            let mut from = vec![0usize; n];
            let mut j = 0;
            self.for_each_in_rail_order(n, cx, |x| {
                if let Some(slot) = from.get_mut(x) {
                    *slot = j;
                }
                j += 1;
            })?;
            for &j in &from {
                out.extend_from_slice(unit(j));
            }
        } else {
            self.for_each_in_rail_order(n, cx, |x| out.extend_from_slice(unit(x)))?;
        }
        Ok(out)
    }
}
