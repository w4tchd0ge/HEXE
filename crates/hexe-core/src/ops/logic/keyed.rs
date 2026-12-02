//! `add`, `sub`, `and`, `or`: combine each byte with a repeating key byte.
//!
//! CyberChef's `ADD`, `SUB`, `AND` and `OR`, written here from their
//! description: the key repeats over the input from its first byte, ADD and
//! SUB wrap around modulo 256, and there are no key schemes (CyberChef gives
//! these four none; `xor` in the crypto group has them). One difference: an
//! empty key leaves the input unchanged here, where CyberChef treats it as
//! the key `00`, which empties every byte under AND.

use serde_json::Value;

use super::{map_bytes, typed};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Largest key, in bytes (as `xor`).
const MAX_KEY: usize = 4096;

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "key",
    label: "Key",
    help: "Repeats over the input; an empty key leaves the input unchanged",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bytes {
        max: MAX_KEY,
        formats: &[
            ByteFormat::Hex,
            ByteFormat::Decimal,
            ByteFormat::Binary,
            ByteFormat::Base64,
            ByteFormat::Utf8,
            ByteFormat::Latin1,
        ],
        default_format: ByteFormat::Hex,
        default: "",
    },
}];

/// Registry entry for `add`.
pub(super) const ADD: OpSpec = OpSpec {
    id: "add",
    title: "ADD",
    group: OpGroup::Logic,
    help: "Add a repeating key to each byte, modulo 256",
    description: "Adds the key to the input byte by byte, repeating the key over the input, \
        and keeps the low eight bits of each sum (addition modulo 256: ff + 02 = 01). An empty \
        key leaves the input unchanged. SUB with the same key undoes it. Works on bytes: the \
        input need not be text.",
    names: &[],
    keywords: &[
        "addition",
        "plus",
        "arithmetic",
        "bitwise",
        "obfuscation",
        "key",
    ],
    args: ARGS,
    build: build_add,
    summary: None,
};

/// Registry entry for `sub`.
pub(super) const SUB: OpSpec = OpSpec {
    id: "sub",
    title: "SUB",
    group: OpGroup::Logic,
    help: "Subtract a repeating key from each byte, modulo 256",
    description: "Subtracts the key from the input byte by byte, repeating the key over the \
        input, and wraps a negative difference around modulo 256 (01 - 02 = ff). An empty key \
        leaves the input unchanged. ADD with the same key undoes it. Works on bytes: the input \
        need not be text.",
    names: &[],
    keywords: &[
        "subtract",
        "subtraction",
        "minus",
        "arithmetic",
        "bitwise",
        "obfuscation",
        "key",
    ],
    args: ARGS,
    build: build_sub,
    summary: None,
};

/// Registry entry for `and`.
pub(super) const AND: OpSpec = OpSpec {
    id: "and",
    title: "AND",
    group: OpGroup::Logic,
    help: "Bitwise AND each byte with a repeating key",
    description: "ANDs the input with the key byte by byte, repeating the key over the input: \
        a bit stays set only where it is set in both (a mask). An empty key leaves the input \
        unchanged (CyberChef zeroes every byte instead). Works on bytes: the input need not be \
        text.",
    names: &[],
    keywords: &["bitwise", "mask", "conjunction", "key"],
    args: ARGS,
    build: build_and,
    summary: None,
};

/// Registry entry for `or`.
pub(super) const OR: OpSpec = OpSpec {
    id: "or",
    title: "OR",
    group: OpGroup::Logic,
    help: "Bitwise OR each byte with a repeating key",
    description: "ORs the input with the key byte by byte, repeating the key over the input: a \
        bit is set where it is set in either. An empty key leaves the input unchanged. Works on \
        bytes: the input need not be text.",
    names: &[],
    keywords: &["bitwise", "inclusive or", "disjunction", "set bits", "key"],
    args: ARGS,
    build: build_or,
    summary: None,
};

/// Which of the four combinations a [`Keyed`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Add,
    Sub,
    And,
    Or,
}

impl Kind {
    /// The operation's id.
    fn id(self) -> &'static str {
        match self {
            Kind::Add => ADD.id,
            Kind::Sub => SUB.id,
            Kind::And => AND.id,
            Kind::Or => OR.id,
        }
    }

    /// `byte` combined with `key`.
    fn apply(self, byte: u8, key: u8) -> u8 {
        match self {
            Kind::Add => byte.wrapping_add(key),
            Kind::Sub => byte.wrapping_sub(key),
            Kind::And => byte & key,
            Kind::Or => byte | key,
        }
    }
}

/// A built `add`, `sub`, `and` or `or`.
#[derive(Debug, Clone)]
struct Keyed {
    kind: Kind,
    key: Vec<u8>,
}

fn build(kind: Kind, args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Keyed {
        kind,
        key: args.bytes("key").to_vec(),
    }))
}

fn build_add(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(Kind::Add, args)
}

fn build_sub(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(Kind::Sub, args)
}

fn build_and(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(Kind::And, args)
}

fn build_or(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(Kind::Or, args)
}

impl Operation for Keyed {
    fn id(&self) -> &str {
        self.kind.id()
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let len = self.key.len();
        if len == 0 {
            return map_bytes(input, cx, |_, b| b);
        }
        map_bytes(input, cx, |i, b| match self.key.get(i % len) {
            Some(&k) => self.kind.apply(b, k),
            None => b,
        })
    }
}
