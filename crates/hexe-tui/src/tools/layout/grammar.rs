//! The persisted form of a layout tree (`panels.md` 11.1):
//! `cols(55:request, 45:rows(60:response, 40:cast_settings))`,
//! `tabs(response, cast_settings; shown=response)` for a deck, leaves named
//! by the view's stable pane ids. A split's shares are all given or all left
//! out (left out: the view's default sizing, a content-fit split follows its
//! content). Bounded and total: a hostile string is an error, never a panic,
//! and a tree that does not match the view is refused whole.

use super::{normalize_ratio, LayoutTree, Node, Orientation, PaneIx};

/// Longest persisted tree read.
pub const MAX_LEN: usize = 2048;
/// Deepest nesting read (`panels.md` 11.1).
pub const MAX_DEPTH: usize = 6;
/// Most leaves read.
pub const MAX_LEAVES: usize = 12;
/// Longest pane id.
const MAX_ID: usize = 32;

/// Why a persisted tree is ignored (one line for Settings › Problems).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TreeError {
    /// Longer than [`MAX_LEN`].
    #[error("too long")]
    TooLong,
    /// Deeper than [`MAX_DEPTH`].
    #[error("nested deeper than {MAX_DEPTH}")]
    TooDeep,
    /// More than [`MAX_LEAVES`] panes.
    #[error("more than {MAX_LEAVES} panes")]
    TooManyLeaves,
    /// Not the grammar.
    #[error("bad layout at {0}")]
    Syntax(usize),
    /// Shares that do not sum to 100, a zero share, or some shares missing.
    #[error("shares must be given for every pane and sum to 100")]
    Shares,
    /// A pane id the view does not have.
    #[error("pane \"{0}\" unknown")]
    UnknownPane(String),
    /// A pane named twice.
    #[error("pane \"{0}\" named twice")]
    Duplicate(String),
    /// Another arrangement than the view's (moving panes is PL3).
    #[error("a different arrangement of the panes")]
    Shape,
}

/// A parsed tree, before it is matched against a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// `cols(…)` / `rows(…)`: the axis, the shares (if given), the children.
    Split(Orientation, Option<Vec<u16>>, Vec<Parsed>),
    /// A deck, with the shown member.
    Tabs(Vec<String>, Option<String>),
    /// A pane.
    Pane(String),
}

/// Parses `text` with the bounds above.
pub fn parse(text: &str) -> Result<Parsed, TreeError> {
    if text.len() > MAX_LEN {
        return Err(TreeError::TooLong);
    }
    let mut p = Parser {
        s: text.as_bytes(),
        at: 0,
        leaves: 0,
    };
    let node = p.node(0)?;
    p.ws();
    if p.at != p.s.len() {
        return Err(TreeError::Syntax(p.at));
    }
    Ok(node)
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    leaves: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.at) == Some(&c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), TreeError> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(TreeError::Syntax(self.at))
        }
    }

    fn word(&mut self) -> Result<String, TreeError> {
        self.ws();
        let start = self.at;
        while self
            .s
            .get(self.at)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        {
            self.at += 1;
        }
        let w = self.s.get(start..self.at).unwrap_or_default();
        if w.is_empty() || w.len() > MAX_ID {
            return Err(TreeError::Syntax(start));
        }
        Ok(String::from_utf8_lossy(w).into_owned())
    }

    fn leaf(&mut self) -> Result<(), TreeError> {
        self.leaves += 1;
        if self.leaves > MAX_LEAVES {
            Err(TreeError::TooManyLeaves)
        } else {
            Ok(())
        }
    }

    fn node(&mut self, depth: usize) -> Result<Parsed, TreeError> {
        if depth > MAX_DEPTH {
            return Err(TreeError::TooDeep);
        }
        let w = self.word()?;
        match w.as_str() {
            "cols" | "rows" if self.peek_paren() => {
                let axis = if w == "cols" {
                    Orientation::Cols
                } else {
                    Orientation::Rows
                };
                self.expect(b'(')?;
                let mut shares = Vec::new();
                let mut kids = Vec::new();
                loop {
                    shares.push(self.share()?);
                    kids.push(self.node(depth + 1)?);
                    if self.eat(b',') {
                        continue;
                    }
                    self.expect(b')')?;
                    break;
                }
                if kids.len() < 2 {
                    return Err(TreeError::Syntax(self.at));
                }
                let shares = match shares.iter().filter(|s| s.is_some()).count() {
                    0 => None,
                    k if k == shares.len() => {
                        let v: Vec<u16> = shares.into_iter().flatten().collect();
                        let sum: u32 = v.iter().map(|x| u32::from(*x)).sum();
                        if sum != 100 || v.contains(&0) {
                            return Err(TreeError::Shares);
                        }
                        Some(v)
                    }
                    _ => return Err(TreeError::Shares),
                };
                Ok(Parsed::Split(axis, shares, kids))
            }
            "tabs" if self.peek_paren() => {
                self.expect(b'(')?;
                let mut panes = Vec::new();
                let mut shown = None;
                loop {
                    self.leaf()?;
                    panes.push(self.word()?);
                    if self.eat(b',') {
                        continue;
                    }
                    if self.eat(b';') {
                        let key = self.word()?;
                        if key != "shown" {
                            return Err(TreeError::Syntax(self.at));
                        }
                        self.expect(b'=')?;
                        shown = Some(self.word()?);
                    }
                    self.expect(b')')?;
                    break;
                }
                Ok(Parsed::Tabs(panes, shown))
            }
            _ => {
                self.leaf()?;
                Ok(Parsed::Pane(w))
            }
        }
    }

    fn peek_paren(&mut self) -> bool {
        self.ws();
        self.s.get(self.at) == Some(&b'(')
    }

    /// An optional `<share>:` prefix.
    fn share(&mut self) -> Result<Option<u16>, TreeError> {
        self.ws();
        let start = self.at;
        while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        if self.at == start {
            return Ok(None);
        }
        let digits = self.s.get(start..self.at).unwrap_or_default();
        let v: u16 = std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse().ok())
            .filter(|v| *v <= 100)
            .ok_or(TreeError::Shares)?;
        self.expect(b':')?;
        Ok(Some(v))
    }
}

impl LayoutTree {
    /// The live tree in the persisted form ([`parse`] reads it back).
    pub fn to_grammar(&self) -> String {
        let mut out = String::new();
        write_node(&self.root, &self.ids, &mut out);
        out
    }

    /// Applies a persisted tree: its axes, shares and shown deck members.
    /// The arrangement must be the view's own (same splits, same panes in
    /// the same slots); anything else is refused whole and nothing changes.
    pub fn apply_parsed(&mut self, parsed: &Parsed) -> Result<(), TreeError> {
        let mut seen = Vec::new();
        check_ids(parsed, &self.ids, &mut seen)?;
        let mut next = self.root.clone();
        apply_node(&mut next, parsed, &self.ids)?;
        self.root = next;
        Ok(())
    }

    /// [`parse`] then [`Self::apply_parsed`].
    pub fn apply_grammar(&mut self, text: &str) -> Result<(), TreeError> {
        let parsed = parse(text)?;
        self.apply_parsed(&parsed)
    }
}

fn id_of(ids: &[String], p: PaneIx) -> String {
    ids.get(p).cloned().unwrap_or_else(|| format!("pane{p}"))
}

fn write_node(node: &Node, ids: &[String], out: &mut String) {
    match node {
        Node::Slot(s) if s.panes.len() == 1 => {
            out.push_str(&s.panes.first().map(|p| id_of(ids, *p)).unwrap_or_default());
        }
        Node::Slot(s) => {
            out.push_str("tabs(");
            let names: Vec<String> = s.panes.iter().map(|p| id_of(ids, *p)).collect();
            out.push_str(&names.join(", "));
            if let Some(shown) = s.shown() {
                out.push_str("; shown=");
                out.push_str(&id_of(ids, shown));
            }
            out.push(')');
        }
        Node::Split(s) => {
            out.push_str(match s.configured_axis() {
                Orientation::Cols => "cols(",
                Orientation::Rows => "rows(",
            });
            let shares = s.shares.as_ref().filter(|v| v.len() == s.children.len());
            for (i, c) in s.children.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if let Some(v) = shares.and_then(|v| v.get(i)) {
                    out.push_str(&format!("{v}:"));
                }
                write_node(c, ids, out);
            }
            out.push(')');
        }
    }
}

fn check_ids(p: &Parsed, ids: &[String], seen: &mut Vec<String>) -> Result<(), TreeError> {
    let mut one = |id: &String| -> Result<(), TreeError> {
        if !ids.contains(id) {
            return Err(TreeError::UnknownPane(id.clone()));
        }
        if seen.contains(id) {
            return Err(TreeError::Duplicate(id.clone()));
        }
        seen.push(id.clone());
        Ok(())
    };
    match p {
        Parsed::Pane(id) => one(id),
        Parsed::Tabs(panes, shown) => {
            for id in panes {
                one(id)?;
            }
            match shown {
                Some(s) if !panes.contains(s) => Err(TreeError::UnknownPane(s.clone())),
                _ => Ok(()),
            }
        }
        Parsed::Split(_, _, kids) => kids.iter().try_for_each(|k| check_ids(k, ids, seen)),
    }
}

fn apply_node(node: &mut Node, p: &Parsed, ids: &[String]) -> Result<(), TreeError> {
    match (node, p) {
        (Node::Slot(slot), Parsed::Pane(id)) => {
            let names: Vec<String> = slot.panes.iter().map(|x| id_of(ids, *x)).collect();
            if names.len() == 1 && names.first() == Some(id) {
                Ok(())
            } else {
                Err(TreeError::Shape)
            }
        }
        (Node::Slot(slot), Parsed::Tabs(panes, shown)) => {
            let names: Vec<String> = slot.panes.iter().map(|x| id_of(ids, *x)).collect();
            if &names != panes {
                return Err(TreeError::Shape);
            }
            if let Some(s) = shown {
                slot.shown = names.iter().position(|n| n == s).unwrap_or(0);
            }
            Ok(())
        }
        (Node::Split(s), Parsed::Split(axis, shares, kids)) => {
            if kids.len() != s.children.len() {
                return Err(TreeError::Shape);
            }
            if *axis != s.axis {
                if !s.turnable {
                    return Err(TreeError::Shape);
                }
                s.turned = Some(*axis);
            } else {
                s.turned = None;
            }
            match shares {
                Some(v) if !s.resizable => {
                    // A fixed split keeps its sizing; a share saved for it
                    // by hand is not a reason to drop the rest.
                    let _ = v;
                }
                Some(v) => {
                    let v = normalize_ratio(v);
                    s.shares = (s.default_pcts().as_ref() != Some(&v)).then_some(v);
                }
                None => s.shares = None,
            }
            for (c, k) in s.children.iter_mut().zip(kids) {
                apply_node(c, k, ids)?;
            }
            Ok(())
        }
        _ => Err(TreeError::Shape),
    }
}
