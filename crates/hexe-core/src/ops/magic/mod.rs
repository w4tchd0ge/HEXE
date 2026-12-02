//! Magic: find the encoding layers of an input and suggest the recipe that
//! peels them (design `docs/design/transmutations-engine.md` §16).
//!
//! Operations declare *checks* ([`MagicCheck`](crate::ops::MagicCheck)): a
//! pattern their input matches and the arguments to run them with. The
//! search runs every matching check's operation, then again on each
//! output, breadth first to a depth, and ranks what it found by how much
//! it reads like text, a language or a known file type.
//!
//! A search is one call of the `magic` operation, so it runs under the
//! executor and its profile; its class is [`OpClass::Search`], which only
//! the workbench admits. Inside, it spends a fixed work budget
//! ([`MAGIC_WORK`]) and stops at hard caps on nodes, calls and bytes held;
//! it only runs built-in operations of class [`OpClass::Plain`] (never a
//! flow, key-derivation, brute-force or plugin operation). Same input and
//! options, same report: no randomness, no clock.

mod checks;
mod score;
#[cfg(test)]
mod tests;

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock};

use memchr::memmem;

use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;

pub use checks::builtin_checks;

use super::{
    builtins, check_len, lookup, ArgKind, ArgSpec, Args, ArgsError, Cost, MagicCheck, OpClass,
    OpCx, OpDef, OpError, OpGroup, OpRegistry, OpSpec, Operation,
};

/// Work units one search may spend (also what the `magic` step declares).
pub const MAGIC_WORK: u64 = 1 << 24;
/// Bytes of the input a search examines; the rest is ignored (the report
/// says so).
pub const MAX_EXAMINED: usize = 1 << 20;
/// Pieces of data (the input and every result) one search records.
pub const MAX_NODES: u32 = 256;
/// Operation calls one search makes.
pub const MAX_CALLS: u32 = 512;
/// Cap on one inner call's output.
pub const MAX_STEP_OUTPUT: usize = 4 << 20;
/// Bytes of results one search keeps (to compare new results with, and
/// to examine): the input included.
pub const MAX_HELD: usize = 64 << 20;
/// Candidates a report keeps.
pub const MAX_CANDIDATES: usize = 20;
/// Deepest recipe a search builds.
pub const MAX_DEPTH: u8 = 5;
/// Bytes of each candidate's result kept as its preview.
pub const PREVIEW: usize = 256;
/// Longest crib, in bytes.
pub const MAX_CRIB: usize = 256;
/// Longest pattern of a check.
pub const MAX_CHECK_PATTERN: usize = 1024;

/// Bytes of a node's data intensive mode tries its keys on.
const SAMPLE: usize = 256;
/// Brute-force children one node gets at most.
const MAX_BRUTE: usize = 8;
/// Plugin operations' checks one search compiles at most.
const MAX_PLUGIN_CHECKS: usize = 64;

/// How to search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicOptions {
    /// Steps a suggested recipe has at most (0: only describe the input).
    pub depth: u8,
    /// Also try single-byte XOR keys and bit rotations.
    pub intensive: bool,
    /// Compare with more languages than English.
    pub extensive_language: bool,
    /// Text the result should contain (any case); empty: none. With a
    /// crib only candidates containing it are kept.
    pub crib: String,
}

impl Default for MagicOptions {
    fn default() -> Self {
        Self {
            depth: 3,
            intensive: false,
            extensive_language: false,
            crib: String::new(),
        }
    }
}

/// One step of a suggested recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicStep {
    /// The operation id.
    pub op: String,
    /// Its arguments, as a recipe step stores them (a JSON object).
    pub args: Value,
}

/// One suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicCandidate {
    /// The recipe (empty: the input as it is).
    pub steps: Vec<MagicStep>,
    /// The first [`PREVIEW`] bytes of the result.
    pub preview: Vec<u8>,
    /// The result's length.
    pub len: usize,
    /// The rank score (higher is better), times 100.
    pub score: i64,
    /// The result is valid UTF-8.
    pub utf8: bool,
    /// Printable characters, percent.
    pub printable: u8,
    /// Shannon entropy, hundredths of a bit per byte.
    pub entropy: u16,
    /// The language or script it reads like.
    pub language: Option<String>,
    /// The file type its first bytes name.
    pub file_type: Option<&'static str>,
    /// It contains the crib.
    pub crib: bool,
    /// Operations whose checks match the result (what could come next);
    /// a plugin operation's is listed, never run.
    pub matching: Vec<String>,
    /// The last step shows the data in a useful way.
    pub useful: bool,
}

/// Why a search stopped before it had tried everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagicStop {
    /// The work budget was spent.
    Budget,
    /// [`MAX_NODES`] pieces of data were recorded.
    Nodes,
    /// [`MAX_CALLS`] operation calls were made.
    Calls,
    /// [`MAX_HELD`] bytes of results were kept.
    Memory,
    /// The run's deadline passed (the results found so far are kept).
    Deadline,
}

impl MagicStop {
    /// Why, in words (`the work budget was spent`).
    pub fn text(self) -> &'static str {
        match self {
            Self::Budget => "the work budget was spent",
            Self::Nodes => "256 results were examined",
            Self::Calls => "512 operation calls were made",
            Self::Memory => "64 MiB of results were kept",
            Self::Deadline => "the deadline passed",
        }
    }
}

/// A search's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicReport {
    /// The best first, at most [`MAX_CANDIDATES`].
    pub candidates: Vec<MagicCandidate>,
    /// The input's length.
    pub input_len: usize,
    /// How much of it was examined.
    pub examined: usize,
    /// Pieces of data examined.
    pub nodes: u32,
    /// Operation calls made.
    pub calls: u32,
    /// Why it stopped early, if it did.
    pub stopped: Option<MagicStop>,
    /// Calls left out because one alone cost more work or memory than was
    /// left (a quadratic decoder on a large input).
    pub skipped: u32,
    /// Results dropped because they were over [`MAX_STEP_OUTPUT`] (a
    /// decompression bomb).
    pub over_cap: u32,
    /// Work units spent (of [`MAGIC_WORK`]).
    pub work: u64,
}

/// A built-in check, compiled once, with its operation built.
struct Prepared {
    spec: &'static OpSpec,
    check: &'static MagicCheck<'static>,
    pattern: Option<Regex>,
    output: Option<Regex>,
    args: Value,
    built: Box<dyn Operation>,
}

/// Compiles a check pattern under the caps: start-anchored, Unicode off,
/// bounded program size.
pub fn compile_check(pattern: &str, case_insensitive: bool) -> Result<Regex, String> {
    if !pattern.starts_with('^') && !pattern.starts_with("(?s)^") {
        return Err("a check pattern starts with ^".to_owned());
    }
    if pattern.len() > MAX_CHECK_PATTERN {
        return Err(format!(
            "a check pattern is at most {MAX_CHECK_PATTERN} bytes"
        ));
    }
    RegexBuilder::new(pattern)
        .unicode(false)
        .case_insensitive(case_insensitive)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .map_err(|e| e.to_string())
}

/// Builds a check's operation from its `args` text.
fn build_check(spec: &OpSpec, args: &str) -> Result<(Value, Box<dyn Operation>), String> {
    let value: Value = serde_json::from_str(args).map_err(|e| e.to_string())?;
    let parsed = Args::parse(spec.args, &value).map_err(|e| e.to_string())?;
    let built = OpDef::build(spec, &parsed).map_err(|e| e.to_string())?;
    Ok((value, built))
}

/// Every built-in check that compiles and builds, in table order (a test
/// pins that none is left out).
static PREPARED: LazyLock<Vec<Prepared>> = LazyLock::new(|| {
    let mut out = Vec::new();
    for (id, list) in checks::TABLE {
        let Some(spec) = lookup(id) else { continue };
        for check in list.iter() {
            let pattern = if check.pattern.is_empty() {
                None
            } else {
                match compile_check(check.pattern, check.case_insensitive) {
                    Ok(r) => Some(r),
                    Err(_) => continue,
                }
            };
            let output = match check
                .output
                .map(|p| compile_check(p, check.case_insensitive))
            {
                Some(Ok(r)) => Some(r),
                Some(Err(_)) => continue,
                None => None,
            };
            let Ok((args, built)) = build_check(spec, check.args) else {
                continue;
            };
            if built.class() != OpClass::Plain {
                continue;
            }
            out.push(Prepared {
                spec,
                check,
                pattern,
                output,
                args,
                built,
            });
        }
    }
    out
});

/// How many built-in checks are usable (tests).
pub fn prepared_checks() -> usize {
    PREPARED.len()
}

/// A plugin operation's check: listed as a claim, never run.
struct Claim {
    op: String,
    pattern: Option<Regex>,
    entropy: Option<(f32, f32)>,
}

impl Claim {
    fn matches(&self, data: &[u8], entropy: f64) -> bool {
        self.entropy
            .is_none_or(|(lo, hi)| (f64::from(lo)..=f64::from(hi)).contains(&entropy))
            && self.pattern.as_ref().is_none_or(|r| r.is_match(data))
    }
}

/// The checks of the plugin operations loaded now, compiled under the caps.
fn plugin_claims() -> Vec<Claim> {
    let ops = OpRegistry::installed();
    let mut out = Vec::new();
    for entry in ops.catalog().into_iter().filter(|e| e.plugin) {
        let Some(def) = ops.lookup(&entry.id) else {
            continue;
        };
        for check in def.meta().checks {
            if out.len() >= MAX_PLUGIN_CHECKS {
                return out;
            }
            let pattern = if check.pattern.is_empty() {
                None
            } else {
                match compile_check(check.pattern, check.case_insensitive) {
                    Ok(r) => Some(r),
                    Err(_) => continue,
                }
            };
            if pattern.is_some() || check.entropy.is_some() {
                out.push(Claim {
                    op: entry.id.clone(),
                    pattern,
                    entropy: check.entropy,
                });
            }
        }
    }
    out
}

/// One piece of data waiting to be examined.
struct Node {
    steps: Vec<MagicStep>,
    data: Arc<[u8]>,
    useful: bool,
    /// Reached by a brute-force step (none follows directly).
    brute: bool,
    /// A brute-force step is anywhere in its recipe: it is only reported
    /// when clearly readable (QA-TX17-T3).
    brute_any: bool,
}

/// A recorded candidate and the order it was found in.
struct Found {
    cand: MagicCandidate,
    order: usize,
    no_steps_but_matching: bool,
}

/// The caps of one search (tests lower them).
#[derive(Debug, Clone, Copy)]
struct Limits {
    work: u64,
    nodes: u32,
    calls: u32,
    held: usize,
}

/// The caps every search has.
const LIMITS: Limits = Limits {
    work: MAGIC_WORK,
    nodes: MAX_NODES,
    calls: MAX_CALLS,
    held: MAX_HELD,
};

/// One search's state.
struct Search<'c> {
    cx: &'c OpCx<'c>,
    opts: &'c MagicOptions,
    limits: Limits,
    crib: Vec<u8>,
    work_left: u64,
    nodes: u32,
    calls: u32,
    /// Bytes of results kept (in `seen`), the input included.
    held: usize,
    /// Results seen so far by hash, each compared byte for byte (a hash is
    /// only the bucket).
    seen: HashMap<u64, Vec<Arc<[u8]>>>,
    found: Vec<Found>,
    stopped: Option<MagicStop>,
    skipped: u32,
    over_cap: u32,
    claims: Vec<Claim>,
}

fn hash_of(data: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

/// Whether `data` contains `crib` (lower-case ASCII), ignoring ASCII case:
/// one lower-casing pass and one linear substring search (QA TX-T17 #1).
fn contains_crib(data: &[u8], crib: &[u8]) -> bool {
    if crib.is_empty() {
        return false;
    }
    let lower = data.to_ascii_lowercase();
    memmem::find(&lower, crib).is_some()
}

/// What examining a node of `len` bytes costs: the property pass (twice
/// over the data), the crib scan, and the check scans, a regex scan of 64
/// bytes charged a quarter unit (they are start-anchored and most stop at
/// the first bytes; the charge assumes they all read everything).
fn examine_work(len: usize, scans: usize, crib: bool) -> u64 {
    let pass = Cost::linear(len).work;
    let per = 2 + u64::from(crib) + u64::try_from(scans.div_ceil(4)).unwrap_or(u64::MAX);
    pass.saturating_mul(per)
}

impl Search<'_> {
    /// Spends `work`; false (and stopped) when the budget cannot pay.
    fn charge(&mut self, work: u64) -> bool {
        if work > self.work_left {
            self.work_left = 0;
            self.stopped.get_or_insert(MagicStop::Budget);
            return false;
        }
        self.work_left -= work;
        true
    }

    /// The prepared checks `data` matches, by index.
    fn matching(&self, data: &[u8], entropy: f64) -> Vec<usize> {
        PREPARED
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                if let Some((lo, hi)) = p.check.entropy {
                    if entropy < f64::from(lo) || entropy > f64::from(hi) {
                        return false;
                    }
                }
                match &p.pattern {
                    Some(r) => r.is_match(data),
                    None => p.check.entropy.is_some(),
                }
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Examines `node`: records it, and returns its children when it is
    /// above the last level.
    fn examine(&mut self, node: &Node, expand: bool) -> Result<Vec<Node>, OpError> {
        self.cx.check()?;
        let data: &[u8] = &node.data;
        let props = score::props(data, self.opts.extensive_language);
        let matched = self.matching(data, props.entropy);
        let crib = contains_crib(data, &self.crib);
        let mut matching: Vec<String> = Vec::new();
        for &i in &matched {
            let id = PREPARED[i].spec.id;
            if !matching.iter().any(|m| m == id) {
                matching.push(id.to_owned());
            }
        }
        for c in &self.claims {
            if c.matches(data, props.entropy) && !matching.contains(&c.op) {
                matching.push(c.op.clone());
            }
        }
        // A brute-force key that only maps printable text to printable text
        // scores like its input: such a result is kept only when it is
        // clearly readable (a language, a file type or the crib).
        let clear = props.language.is_some() || props.file_type.is_some() || crib;
        let keep = !data.is_empty()
            && (!node.brute_any || clear)
            && (props.fit >= 0.3
                || props.file_type.is_some()
                || props.utf8
                || !matching.is_empty()
                || crib
                || node.useful);
        if keep {
            let order = self.found.len();
            self.found.push(Found {
                no_steps_but_matching: node.steps.is_empty() && !matching.is_empty(),
                cand: MagicCandidate {
                    score: score::score(&props, node.steps.len(), node.useful, crib),
                    steps: node.steps.clone(),
                    preview: data.get(..PREVIEW).unwrap_or(data).to_vec(),
                    len: data.len(),
                    utf8: props.utf8,
                    printable: (props.printable * 100.0).round().clamp(0.0, 100.0) as u8,
                    entropy: (props.entropy * 100.0).round().clamp(0.0, 800.0) as u16,
                    language: props.language,
                    file_type: props.file_type,
                    crib,
                    matching,
                    useful: node.useful,
                },
                order,
            });
        }
        if !expand {
            return Ok(Vec::new());
        }
        let mut children = Vec::new();
        let mut tried: Vec<(&'static str, &Value)> = Vec::new();
        for &i in &matched {
            let p = &PREPARED[i];
            // Two patterns of one operation with the same arguments: once.
            if tried
                .iter()
                .any(|(id, a)| *id == p.spec.id && **a == p.args)
            {
                continue;
            }
            tried.push((p.spec.id, &p.args));
            let step = MagicStep {
                op: p.spec.id.to_owned(),
                args: p.args.clone(),
            };
            let Some(out) = self.call(p.built.as_ref(), data)? else {
                if self.stopped.is_some() {
                    break;
                }
                continue;
            };
            if p.output.as_ref().is_some_and(|o| !o.is_match(&out)) {
                continue;
            }
            if let Some(child) = self.child(node, step, out, p.check.useful, false) {
                children.push(child);
            }
            if self.stopped.is_some() {
                break;
            }
        }
        if self.opts.intensive && !node.brute && self.stopped.is_none() {
            self.brute(node, &mut children)?;
        }
        Ok(children)
    }

    /// Makes one inner call under the budget. `None`: the call failed on
    /// its input, or a cap stopped the search (see `stopped`).
    fn call(&mut self, op: &dyn Operation, data: &[u8]) -> Result<Option<Vec<u8>>, OpError> {
        if self.calls >= self.limits.calls {
            self.stopped.get_or_insert(MagicStop::Calls);
            return Ok(None);
        }
        let cost = op.cost(data.len());
        // A call that alone costs more than is left is skipped, not the end
        // of the search: cheaper ones may still fit.
        if cost.memory > self.cx.memory || cost.work > self.work_left {
            self.skipped += 1;
            return Ok(None);
        }
        self.work_left -= cost.work;
        self.calls += 1;
        self.cx.check()?;
        // The inner cap is Magic's own, never the caller's output cap: the
        // report must not depend on how much of it the caller can take.
        let inner = OpCx {
            limit: MAX_STEP_OUTPUT,
            ..*self.cx
        };
        match op.run(data, &inner) {
            Ok(out) => {
                if !self.charge(Cost::linear(out.len()).work) {
                    return Ok(None);
                }
                Ok(Some(out))
            }
            Err(e @ (OpError::Cancelled | OpError::TimedOut)) => Err(e),
            Err(OpError::OutputTooLarge { .. }) => {
                self.over_cap += 1;
                Ok(None)
            }
            Err(_) => Ok(None),
        }
    }

    /// A child of `node` holding `out`, unless the bytes are empty or were
    /// seen before (the first, shortest recipe keeps them) or too much is
    /// held.
    fn child(
        &mut self,
        node: &Node,
        step: MagicStep,
        out: Vec<u8>,
        useful: bool,
        brute: bool,
    ) -> Option<Node> {
        if out.is_empty() || self.was_seen(&out) {
            return None;
        }
        if self.held.saturating_add(out.len()) > self.limits.held {
            self.stopped.get_or_insert(MagicStop::Memory);
            return None;
        }
        let out: Arc<[u8]> = Arc::from(out);
        self.remember(&out);
        let mut steps = node.steps.clone();
        steps.push(step);
        Some(Node {
            steps,
            data: out,
            useful,
            brute,
            brute_any: brute || node.brute_any,
        })
    }

    /// Whether these bytes were a result (or the input) already.
    fn was_seen(&self, data: &[u8]) -> bool {
        self.seen
            .get(&hash_of(data))
            .is_some_and(|bucket| bucket.iter().any(|d| **d == *data))
    }

    /// Keeps `data` to compare later results with.
    fn remember(&mut self, data: &Arc<[u8]>) {
        self.held += data.len();
        self.seen
            .entry(hash_of(data))
            .or_default()
            .push(Arc::clone(data));
    }

    /// Intensive mode: single-byte XOR keys and bit rotations tried on a
    /// sample; the most printable few run on the whole data.
    fn brute(&mut self, node: &Node, children: &mut Vec<Node>) -> Result<(), OpError> {
        let data: &[u8] = &node.data;
        let sample = data.get(..SAMPLE).unwrap_or(data);
        if sample.is_empty() {
            return Ok(());
        }
        // 262 passes over the sample.
        if !self.charge(262 * (Cost::linear(sample.len()).work)) {
            return Ok(());
        }
        let printable = |f: &dyn Fn(u8) -> u8| {
            sample
                .iter()
                .filter(|&&b| matches!(f(b), 0x20..=0x7e | b'\t' | b'\n' | b'\r'))
                .count()
        };
        // (printable count, kind order, op, args)
        let mut tries: Vec<(usize, usize, &'static str, Value)> = Vec::new();
        for k in 1..=255u8 {
            let n = printable(&|b| b ^ k);
            tries.push((
                n,
                usize::from(k),
                "xor",
                serde_json::json!({ "key": format!("{k:02x}") }),
            ));
        }
        for r in 1..=7u32 {
            let n = printable(&|b| b.rotate_right(r));
            tries.push((
                n,
                255 + r as usize,
                "rotate-right",
                serde_json::json!({ "amount": r }),
            ));
        }
        let floor = (sample.len() * 9).div_ceil(10);
        tries.retain(|t| t.0 >= floor);
        tries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        tries.truncate(MAX_BRUTE);
        for (_, _, id, args) in tries {
            let Some(spec) = lookup(id) else { continue };
            let Ok(parsed) = Args::parse(spec.args, &args) else {
                continue;
            };
            let Ok(op) = OpDef::build(spec, &parsed) else {
                continue;
            };
            // Held to the table operations' rule: only plain operations
            // run inside a search (QA TX-T17 #7).
            if op.class() != OpClass::Plain {
                continue;
            }
            let Some(out) = self.call(op.as_ref(), data)? else {
                if self.stopped.is_some() {
                    break;
                }
                continue;
            };
            let step = MagicStep {
                op: id.to_owned(),
                args,
            };
            if let Some(child) = self.child(node, step, out, false, true) {
                children.push(child);
            }
            if self.stopped.is_some() {
                break;
            }
        }
        Ok(())
    }
}

/// Searches `input` for encoding layers (design §16). Fails only when the
/// run is cancelled; every cap and the deadline end the search with what it
/// found ([`MagicReport::stopped`]).
pub fn search(input: &[u8], opts: &MagicOptions, cx: &OpCx<'_>) -> Result<MagicReport, OpError> {
    search_with(input, opts, cx, LIMITS)
}

fn search_with(
    input: &[u8],
    opts: &MagicOptions,
    cx: &OpCx<'_>,
    limits: Limits,
) -> Result<MagicReport, OpError> {
    let examined = input.len().min(MAX_EXAMINED);
    let data = input.get(..examined).unwrap_or(input).to_vec();
    let depth = opts.depth.min(MAX_DEPTH);
    let mut s = Search {
        cx,
        opts,
        limits,
        crib: opts
            .crib
            .as_bytes()
            .iter()
            .take(MAX_CRIB)
            .map(u8::to_ascii_lowercase)
            .collect(),
        work_left: limits.work,
        nodes: 0,
        calls: 0,
        held: 0,
        seen: HashMap::new(),
        found: Vec::new(),
        stopped: None,
        skipped: 0,
        over_cap: 0,
        claims: plugin_claims(),
    };
    let data: Arc<[u8]> = Arc::from(data);
    s.remember(&data);
    let scans = PREPARED.len() + s.claims.len();
    let mut frontier = vec![Node {
        steps: Vec::new(),
        data,
        useful: false,
        brute: false,
        brute_any: false,
    }];
    'levels: for level in 0..=depth {
        let mut next = Vec::new();
        for node in frontier {
            if s.nodes >= s.limits.nodes {
                s.stopped.get_or_insert(MagicStop::Nodes);
                break 'levels;
            }
            if !s.charge(examine_work(node.data.len(), scans, !s.crib.is_empty())) {
                break 'levels;
            }
            s.nodes += 1;
            let expand = level < depth && s.stopped.is_none();
            match s.examine(&node, expand) {
                Ok(children) => next.extend(children),
                // Past the deadline: what was found so far is the answer.
                Err(OpError::TimedOut) => {
                    s.stopped = Some(MagicStop::Deadline);
                    break 'levels;
                }
                Err(e) => return Err(e),
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    Ok(s.finish(input.len(), examined))
}

impl Search<'_> {
    fn finish(self, input_len: usize, examined: usize) -> MagicReport {
        let mut found = self.found;
        if !self.crib.is_empty() {
            found.retain(|f| f.cand.crib);
        }
        let any_recipe = found.iter().any(|f| !f.cand.steps.is_empty());
        found.sort_by(|a, b| {
            let last = |f: &Found| any_recipe && f.no_steps_but_matching;
            last(a)
                .cmp(&last(b))
                .then(b.cand.score.cmp(&a.cand.score))
                .then(a.cand.steps.len().cmp(&b.cand.steps.len()))
                .then(a.order.cmp(&b.order))
        });
        found.truncate(MAX_CANDIDATES);
        MagicReport {
            candidates: found.into_iter().map(|f| f.cand).collect(),
            input_len,
            examined,
            nodes: self.nodes,
            calls: self.calls,
            stopped: self.stopped,
            skipped: self.skipped,
            over_cap: self.over_cap,
            work: self.limits.work - self.work_left,
        }
    }
}

// ---- the report as text ------------------------------------------------------

/// `Base64 decode → Hex decode (Delimiter ,)`.
pub fn steps_text(steps: &[MagicStep]) -> String {
    if steps.is_empty() {
        return "(the input as it is · listed last when a decoder matches it)".to_owned();
    }
    steps
        .iter()
        .map(|s| match lookup(&s.op) {
            Some(spec) => {
                let summary = spec.summarize(&s.args);
                if summary.is_empty() {
                    spec.title.to_owned()
                } else {
                    format!("{} ({summary})", spec.title)
                }
            }
            None => s.op.clone(),
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

/// An operation's display name (`Base64 decode`): a built-in's title, a
/// loaded plugin operation's, else the id.
pub fn op_title(id: &str) -> String {
    lookup(id).map_or_else(
        || {
            OpRegistry::installed()
                .lookup(id)
                .map_or_else(|| id.to_owned(), |d| d.meta().title.to_owned())
        },
        |s| s.title.to_owned(),
    )
}

/// A size for notes: `1 MiB`, `1.3 MiB`, `512 KiB`, `300 B` (one wording
/// for the report and the overlay, QA-TX17-T5).
pub fn size_text(n: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    let one = |v: f64, unit: &str| {
        let t = format!("{v:.1}");
        format!("{} {unit}", t.strip_suffix(".0").unwrap_or(&t))
    };
    if n >= MIB {
        one(n as f64 / MIB as f64, "MiB")
    } else if n >= KIB {
        one(n as f64 / KIB as f64, "KiB")
    } else {
        format!("{n} B")
    }
}

/// A score (times 100) with one decimal: `66.0`.
pub fn score_text(score: i64) -> String {
    let sign = if score < 0 { "-" } else { "" };
    let a = score.unsigned_abs();
    format!("{sign}{}.{}", a / 100, (a % 100) / 10)
}

/// `valid UTF-8 · English · entropy 2.85 · printable 100 %`.
pub fn properties_text(c: &MagicCandidate) -> String {
    let mut parts = Vec::new();
    if c.crib {
        parts.push("holds the crib".to_owned());
    }
    if let Some(f) = c.file_type {
        parts.push(format!("file {f}"));
    }
    if let Some(l) = &c.language {
        parts.push(l.clone());
    }
    if c.utf8 {
        parts.push("valid UTF-8".to_owned());
    }
    if c.useful {
        parts.push("readable form".to_owned());
    }
    parts.push(format!("printable {} %", c.printable));
    parts.push(format!(
        "entropy {}.{:02}",
        c.entropy / 100,
        c.entropy % 100
    ));
    if !c.matching.is_empty() {
        let names: Vec<String> = c.matching.iter().map(|id| op_title(id)).collect();
        parts.push(format!("next: {}", names.join(", ")));
    }
    parts.join(" · ")
}

/// The first `max` characters of `bytes`, escaped: control characters and
/// bytes outside valid UTF-8 as `\xNN`, newlines as `\n`.
pub fn preview_text(bytes: &[u8], max: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if n >= max {
                out.push('…');
                return out;
            }
            match c {
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c.is_control() => out.push_str(&format!("\\x{:02x}", u32::from(c))),
                c => out.push(c),
            }
            n += 1;
        }
        for b in chunk.invalid() {
            if n >= max {
                out.push('…');
                return out;
            }
            out.push_str(&format!("\\x{b:02x}"));
            n += 1;
        }
    }
    out
}

impl MagicReport {
    /// The report as the `magic` operation writes it.
    pub fn render(&self, opts: &MagicOptions) -> String {
        let mut out = String::new();
        if self.input_len == 0 {
            out.push_str("Nothing to examine: the input is empty.\n");
            return out;
        }
        if self.candidates.is_empty() {
            out.push_str("Nothing of interest was found in the input.\n");
            out.push_str("Try a greater depth, intensive mode, or a crib.\n");
        } else {
            let n = self.candidates.len();
            out.push_str(&format!(
                "Magic · {n} {} · depth {}{}\n",
                if n == 1 { "candidate" } else { "candidates" },
                opts.depth.min(MAX_DEPTH),
                if opts.intensive { " · intensive" } else { "" }
            ));
        }
        if self.examined < self.input_len {
            out.push_str(&format!(
                "Only the first {} of {} was examined.\n",
                size_text(self.examined),
                size_text(self.input_len)
            ));
        }
        if let Some(why) = self.stopped {
            out.push_str(&format!("Stopped early: {}.\n", why.text()));
        }
        if self.over_cap > 0 {
            out.push_str(&format!(
                "{} {} over {} not kept.\n",
                self.over_cap,
                if self.over_cap == 1 {
                    "result"
                } else {
                    "results"
                },
                size_text(MAX_STEP_OUTPUT)
            ));
        }
        if self.skipped > 0 {
            out.push_str(&format!(
                "{} operation {} skipped · over the budget.\n",
                self.skipped,
                if self.skipped == 1 {
                    "call was"
                } else {
                    "calls were"
                }
            ));
        }
        for (i, c) in self.candidates.iter().enumerate() {
            out.push_str(&format!(
                "\n{}. {}   score {}\n   {}\n   {}\n",
                i + 1,
                steps_text(&c.steps),
                score_text(c.score),
                preview_text(&c.preview, 80),
                properties_text(c)
            ));
        }
        out
    }
}

// ---- the operation -------------------------------------------------------------

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "depth",
        label: "Depth",
        help: "Most steps a suggested recipe has (0 only describes the input)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_DEPTH as i64,
            default: 3,
        },
    },
    ArgSpec {
        key: "intensive",
        label: "Intensive mode",
        help: "Also try single-byte XOR keys and bit rotations",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "extensive_language",
        label: "Extensive language support",
        help: "Compare with six more languages than English",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "crib",
        label: "Crib",
        help: "Text the result should contain, any case; only such results are kept",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_CRIB,
            default: "",
        },
    },
];

/// Registry entry.
pub(crate) const SPEC: OpSpec = OpSpec {
    id: "magic",
    title: "Magic",
    group: OpGroup::Extract,
    help: "Detect encoding layers and suggest a recipe",
    description: "Tries every decoder whose input the data looks like, then again on each result, up to the depth, and lists the recipes whose results read most like text, a language or a known file type, best first, with a preview. Any bytes are accepted (binary input is matched byte for byte). It only suggests: nothing is applied. One search spends a fixed budget and examines at most the first 1 MiB; it runs only in the workbench (a payload or a sample refuses it).",
    names: &["Magic"],
    keywords: &["detect", "auto", "guess", "identify", "decode", "layers", "suggest"],
    args: ARGS,
    build,
    summary: None,
};

/// The built `magic` step.
#[derive(Debug, Clone)]
struct MagicOp {
    opts: MagicOptions,
}

impl Operation for MagicOp {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let report = search(input, &self.opts, cx)?;
        check_len(report.render(&self.opts).into_bytes(), cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: MAGIC_WORK.saturating_add(Cost::linear(input_len).work),
            memory: MAX_HELD as u64,
        }
    }

    fn class(&self) -> OpClass {
        OpClass::Search
    }
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    Ok(Box::new(MagicOp {
        opts: MagicOptions {
            depth: u8::try_from(args.int("depth")).unwrap_or(3).min(MAX_DEPTH),
            intensive: args.flag("intensive"),
            extensive_language: args.flag("extensive_language"),
            crib: args.text("crib").to_owned(),
        },
    }))
}

/// Every built-in operation with checks, for the docs and tests.
pub fn operations_with_checks() -> Vec<&'static str> {
    builtins()
        .filter(|s| !builtin_checks(s.id).is_empty())
        .map(|s| s.id)
        .collect()
}
