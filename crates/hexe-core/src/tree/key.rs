//! Node keys, their canonical text encoding and the node id
//! (`docs/arch/semantic-tree.md` §4, decision O3).
//!
//! **Canonical encoding.** A key path is its segments joined by `/`, root
//! first. A segment is a key in one of these forms:
//!
//! ```text
//! <slot>                      Slot (`:` escaped, so it never has a raw `:`)
//! history:<i64>               History
//! finding:<uuid>              Finding (FindingId text)
//! recast-tab:<u64>            RecastTab
//! entity:<ref text>           Entity (EntityRef text)
//! insertion:<start>-<end>     Insertion
//! job:<i64>                   Job
//! scan:<id>                   Scan
//! intercept:<u64>             Intercept
//! ws-message:<i64>            WsMessage
//! thread:<id>                 Thread
//! plugin:<plugin>:<key>       Plugin (`:` escaped in the plugin id)
//! ordinal:<u32>               Ordinal
//! ```
//!
//! Text payloads escape `%`, `/` and ASCII controls as `%XX` (upper-case
//! hex); everything else, other Unicode included, stays as UTF-8. Numbers
//! are plain decimal with no sign on unsigned values, no `+` and no leading
//! zeros. Decoding accepts only the canonical spelling, so `encode` and
//! `decode` are inverse and one key has exactly one text.
//!
//! **Node id.** [`NodeId`] is FNV-1a 64 over the UTF-8 bytes of the
//! canonical path. FNV-1a is a fold over bytes, so a child's id continues
//! its parent's: `id(path/seg) = fnv(id(path), "/" + seg)`, and no path
//! string is ever built. Stable across Rust versions and platforms (unlike
//! `DefaultHasher`); a golden test pins it.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::apprentice::driver::thread::ThreadId;
use crate::findings::FindingId;
use crate::graph::view::EntityRef;
use crate::history::{HistoryId, WsMessageId};
use crate::intercept::InterceptId;
use crate::jobs::JobId;
use crate::scanner::task::ScanId;

/// FNV-1a 64 offset basis.
pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64 prime.
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Longest plugin key, in bytes (§4).
pub const MAX_PLUGIN_KEY: usize = 64;

/// One segment of a node's identity. Derived from domain ids wherever they
/// exist; never a screen position.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NodeKey {
    /// A structural slot named in code: `recast`, `request`, `tabs`.
    Slot(Cow<'static, str>),
    /// A history row.
    History(HistoryId),
    /// A finding.
    Finding(FindingId),
    /// A Recast tab (session-local id, §13).
    RecastTab(u64),
    /// A graph entity (durable key or old node).
    Entity(EntityRef),
    /// A byte span in the message being edited.
    Insertion {
        /// First byte.
        start: u32,
        /// One past the last byte.
        end: u32,
    },
    /// A job.
    Job(JobId),
    /// A scan.
    Scan(ScanId),
    /// A parked intercept item.
    Intercept(InterceptId),
    /// A recorded WebSocket message (ST5: the sockets view's rows).
    WsMessage(WsMessageId),
    /// An Apprentice thread.
    Thread(ThreadId),
    /// A plugin's own key (at most [`MAX_PLUGIN_KEY`] bytes).
    Plugin {
        /// The plugin id.
        plugin: String,
        /// The plugin's key.
        key: String,
    },
    /// Last resort for items with no domain id (a header line). Discouraged;
    /// never for list rows that have an id.
    Ordinal(u32),
}

/// Why a key text did not decode. Never echoes the text (it may come from a
/// target or a plugin).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// An unknown `tag:`.
    #[error("unknown key kind")]
    UnknownTag,
    /// The payload of a known tag did not parse, or is not canonical.
    #[error("bad {0} key")]
    Malformed(&'static str),
    /// A `%` escape that is invalid, lower-case or not needed, or a raw
    /// character that must be escaped.
    #[error("bad escape in key")]
    BadEscape,
    /// A plugin key over [`MAX_PLUGIN_KEY`] bytes.
    #[error("plugin key is {0} bytes (at most {MAX_PLUGIN_KEY})")]
    PluginKeyTooLong(usize),
    /// An empty path.
    #[error("empty key path")]
    EmptyPath,
}

impl NodeKey {
    /// A slot named in code.
    pub const fn slot(name: &'static str) -> Self {
        Self::Slot(Cow::Borrowed(name))
    }

    /// A plugin key.
    pub fn plugin(plugin: impl Into<String>, key: impl Into<String>) -> Self {
        Self::Plugin {
            plugin: plugin.into(),
            key: key.into(),
        }
    }

    /// Checks the rules a key's type cannot carry (the plugin key cap).
    pub fn check(&self) -> Result<(), KeyError> {
        match self {
            Self::Plugin { key, .. } if key.len() > MAX_PLUGIN_KEY => {
                Err(KeyError::PluginKeyTooLong(key.len()))
            }
            _ => Ok(()),
        }
    }

    /// Writes the canonical segment text to `out`.
    pub fn encode_into<W: fmt::Write + ?Sized>(&self, out: &mut W) -> fmt::Result {
        match self {
            Self::Slot(s) => escape_into(s, true, out),
            Self::History(id) => write!(out, "history:{}", id.0),
            Self::Finding(id) => write!(out, "finding:{id}"),
            Self::RecastTab(t) => write!(out, "recast-tab:{t}"),
            Self::Entity(e) => {
                out.write_str("entity:")?;
                escape_into(&e.to_string(), false, out)
            }
            Self::Insertion { start, end } => write!(out, "insertion:{start}-{end}"),
            Self::Job(id) => write!(out, "job:{}", id.0),
            Self::Scan(id) => {
                out.write_str("scan:")?;
                escape_into(id.as_str(), false, out)
            }
            Self::Intercept(id) => write!(out, "intercept:{}", id.0),
            Self::WsMessage(id) => write!(out, "ws-message:{}", id.0),
            Self::Thread(id) => {
                out.write_str("thread:")?;
                escape_into(&id.to_string(), false, out)
            }
            Self::Plugin { plugin, key } => {
                out.write_str("plugin:")?;
                escape_into(plugin, true, out)?;
                out.write_char(':')?;
                escape_into(key, false, out)
            }
            Self::Ordinal(n) => write!(out, "ordinal:{n}"),
        }
    }

    /// The canonical segment text.
    pub fn encoded(&self) -> String {
        let mut s = String::new();
        // Writing to a String cannot fail.
        let _ = self.encode_into(&mut s);
        s
    }

    /// Decodes one canonical segment.
    pub fn decode(seg: &str) -> Result<Self, KeyError> {
        let Some((tag, payload)) = seg.split_once(':') else {
            return Ok(Self::Slot(Cow::Owned(unescape(seg, true)?)));
        };
        Ok(match tag {
            "history" => Self::History(HistoryId(canon_num(payload, "history")?)),
            "finding" => {
                let id: FindingId = payload
                    .parse()
                    .map_err(|_| KeyError::Malformed("finding"))?;
                if id.to_string() != payload {
                    return Err(KeyError::Malformed("finding"));
                }
                Self::Finding(id)
            }
            "recast-tab" => Self::RecastTab(canon_num(payload, "recast-tab")?),
            "entity" => {
                let text = unescape(payload, false)?;
                let e: EntityRef = text.parse().map_err(|_| KeyError::Malformed("entity"))?;
                if e.to_string() != text {
                    return Err(KeyError::Malformed("entity"));
                }
                Self::Entity(e)
            }
            "insertion" => {
                let (a, b) = payload
                    .split_once('-')
                    .ok_or(KeyError::Malformed("insertion"))?;
                Self::Insertion {
                    start: canon_num(a, "insertion")?,
                    end: canon_num(b, "insertion")?,
                }
            }
            "job" => Self::Job(JobId(canon_num(payload, "job")?)),
            "scan" => {
                let text = unescape(payload, false)?;
                let id = ScanId::parse(&text).ok_or(KeyError::Malformed("scan"))?;
                if id.as_str() != text {
                    return Err(KeyError::Malformed("scan"));
                }
                Self::Scan(id)
            }
            "intercept" => Self::Intercept(InterceptId(canon_num(payload, "intercept")?)),
            "ws-message" => Self::WsMessage(WsMessageId(canon_num(payload, "ws-message")?)),
            "thread" => {
                let text = unescape(payload, false)?;
                let id = ThreadId::parse(&text).ok_or(KeyError::Malformed("thread"))?;
                if id.to_string() != text {
                    return Err(KeyError::Malformed("thread"));
                }
                Self::Thread(id)
            }
            "plugin" => {
                let (p, k) = payload
                    .split_once(':')
                    .ok_or(KeyError::Malformed("plugin"))?;
                let key = Self::Plugin {
                    plugin: unescape(p, true)?,
                    key: unescape(k, false)?,
                };
                key.check()?;
                key
            }
            "ordinal" => Self::Ordinal(canon_num(payload, "ordinal")?),
            _ => return Err(KeyError::UnknownTag),
        })
    }
}

/// A decimal number in its one canonical spelling.
fn canon_num<T>(s: &str, what: &'static str) -> Result<T, KeyError>
where
    T: std::str::FromStr + fmt::Display,
{
    let n: T = s.parse().map_err(|_| KeyError::Malformed(what))?;
    if n.to_string() == s {
        Ok(n)
    } else {
        Err(KeyError::Malformed(what))
    }
}

/// True for a character a text payload writes as `%XX`.
fn must_escape(c: char, colon: bool) -> bool {
    c == '%' || c == '/' || (colon && c == ':') || c.is_ascii_control()
}

fn escape_into<W: fmt::Write + ?Sized>(s: &str, colon: bool, out: &mut W) -> fmt::Result {
    for c in s.chars() {
        if must_escape(c, colon) {
            // Every escaped character is ASCII: one byte.
            write!(out, "%{:02X}", c as u32)?;
        } else {
            out.write_char(c)?;
        }
    }
    Ok(())
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Reverses [`escape_into`], accepting only its exact output.
fn unescape(s: &str, colon: bool) -> Result<String, KeyError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '%' {
            let bytes = s.as_bytes();
            let hi = bytes.get(i + 1).copied().and_then(hex);
            let lo = bytes.get(i + 2).copied().and_then(hex);
            let (Some(hi), Some(lo)) = (hi, lo) else {
                return Err(KeyError::BadEscape);
            };
            let ch = char::from((hi << 4) | lo);
            if !ch.is_ascii() || !must_escape(ch, colon) {
                return Err(KeyError::BadEscape);
            }
            out.push(ch);
            chars.next();
            chars.next();
        } else if must_escape(c, colon) {
            return Err(KeyError::BadEscape);
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

impl fmt::Display for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.encode_into(f)
    }
}

impl Serialize for NodeKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.encoded())
    }
}

impl<'de> Deserialize<'de> for NodeKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::decode(&s).map_err(serde::de::Error::custom)
    }
}

/// The canonical text of a key path (segments joined by `/`).
pub fn encode_path(path: &[NodeKey]) -> String {
    let mut s = String::new();
    for (i, k) in path.iter().enumerate() {
        if i > 0 {
            s.push('/');
        }
        // Writing to a String cannot fail.
        let _ = k.encode_into(&mut s);
    }
    s
}

/// Decodes a canonical key path.
pub fn decode_path(text: &str) -> Result<Vec<NodeKey>, KeyError> {
    if text.is_empty() {
        return Err(KeyError::EmptyPath);
    }
    text.split('/').map(NodeKey::decode).collect()
}

/// An FNV-1a 64 fold, written to as text.
#[derive(Debug, Clone, Copy)]
pub struct Fnv(pub u64);

impl Fnv {
    /// A fresh fold.
    pub const fn new() -> Self {
        Self(FNV_OFFSET)
    }

    /// Folds `bytes` in.
    #[inline]
    pub fn bytes(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
        self.0 = h;
    }
}

impl Default for Fnv {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Write for Fnv {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

/// Stable node id: FNV-1a 64 over the canonical text of the key path from
/// the root. Survives re-renders, scrolling and reordering because no key
/// is a screen position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl NodeId {
    /// The id of a root whose key is `key`.
    pub fn root(key: &NodeKey) -> Self {
        let mut h = Fnv::new();
        // Fnv's write_str never fails.
        let _ = key.encode_into(&mut h);
        Self(h.0)
    }

    /// The id of this node's child keyed `key`.
    pub fn child(self, key: &NodeKey) -> Self {
        let mut h = Fnv(self.0);
        h.bytes(b"/");
        // Fnv's write_str never fails.
        let _ = key.encode_into(&mut h);
        Self(h.0)
    }

    /// The id of a whole path; `None` for an empty one.
    pub fn of_path(path: &[NodeKey]) -> Option<Self> {
        let (first, rest) = path.split_first()?;
        Some(rest.iter().fold(Self::root(first), |id, k| id.child(k)))
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn fnv(s: &str) -> u64 {
        let mut h = Fnv::new();
        h.bytes(s.as_bytes());
        h.0
    }

    #[test]
    fn fnv_matches_the_published_vectors() {
        assert_eq!(fnv(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn ids_are_pinned() {
        // Golden values: changing the encoding or the hash breaks every
        // saved focus path and Coven presence, so these never move.
        let path = [
            NodeKey::slot("root"),
            NodeKey::slot("traffic"),
            NodeKey::slot("list"),
            NodeKey::History(HistoryId(42)),
        ];
        assert_eq!(encode_path(&path), "root/traffic/list/history:42");
        assert_eq!(
            NodeId::of_path(&path),
            Some(NodeId(fnv("root/traffic/list/history:42")))
        );
        assert_eq!(
            NodeId::root(&NodeKey::slot("root")),
            NodeId(0xa354_fd1f_f0c4_67c5)
        );
        assert_eq!(NodeId::of_path(&path), Some(NodeId(0x0c34_8a2c_f033_353d)));
        let p = [
            NodeKey::slot("root"),
            NodeKey::plugin("acme:x", "row/1"),
            NodeKey::Insertion {
                start: 118,
                end: 123,
            },
        ];
        assert_eq!(
            encode_path(&p),
            "root/plugin:acme%3Ax:row%2F1/insertion:118-123"
        );
        assert_eq!(NodeId::of_path(&p), Some(NodeId(0x7267_b712_2f14_3efd)));
    }

    #[test]
    fn child_ids_continue_the_parent() {
        let a = NodeKey::slot("a");
        let b = NodeKey::RecastTab(3);
        assert_eq!(NodeId::root(&a).child(&b).0, fnv("a/recast-tab:3"));
        assert_eq!(NodeId::of_path(&[]), None);
    }

    fn samples() -> Vec<NodeKey> {
        let finding: FindingId = "01890a5d-ac96-774b-bcce-b302099a8057"
            .parse()
            .unwrap_or_else(|_| unreachable!("valid uuid"));
        vec![
            NodeKey::slot("recast"),
            NodeKey::Slot(Cow::Owned("a:b/c%d\n".into())),
            NodeKey::Slot(Cow::Owned(String::new())),
            NodeKey::History(HistoryId(-7)),
            NodeKey::Finding(finding),
            NodeKey::RecastTab(u64::MAX),
            NodeKey::Entity(
                "host:app.example.test"
                    .parse()
                    .unwrap_or_else(|_| unreachable!("valid ref")),
            ),
            NodeKey::Insertion { start: 0, end: 9 },
            NodeKey::Job(JobId(5)),
            NodeKey::Scan(ScanId::parse("q-abcdefABCDEF").unwrap_or_else(|| unreachable!())),
            NodeKey::Intercept(InterceptId(9)),
            NodeKey::WsMessage(WsMessageId(-3)),
            NodeKey::Thread(ThreadId::main()),
            NodeKey::plugin("p:1", "k:/%"),
            NodeKey::Ordinal(0),
        ]
    }

    #[test]
    fn every_kind_round_trips() {
        for k in samples() {
            let text = k.encoded();
            assert_eq!(NodeKey::decode(&text), Ok(k.clone()), "{text}");
            let json = serde_json::to_string(&k).unwrap_or_default();
            assert_eq!(serde_json::from_str::<NodeKey>(&json).ok(), Some(k));
        }
        let path = samples();
        assert_eq!(decode_path(&encode_path(&path)), Ok(path));
    }

    #[test]
    fn non_canonical_text_is_refused() {
        for bad in [
            "history:+1",
            "history:01",
            "recast-tab:-1",
            "ordinal:",
            "insertion:1",
            "nope:1",
            "a%2fb",
            "a%41",
            "a%3",
            "plugin:x",
            "finding:not-a-uuid",
            "thread:task-0",
        ] {
            assert!(NodeKey::decode(bad).is_err(), "{bad}");
        }
        assert_eq!(decode_path(""), Err(KeyError::EmptyPath));
        let long = format!("plugin:p:{}", "k".repeat(65));
        assert_eq!(NodeKey::decode(&long), Err(KeyError::PluginKeyTooLong(65)));
    }

    proptest! {
        #[test]
        fn text_keys_round_trip(s in any::<String>(), p in any::<String>(), k in "[^\u{0}]{0,64}") {
            let slot = NodeKey::Slot(Cow::Owned(s));
            prop_assert_eq!(NodeKey::decode(&slot.encoded()), Ok(slot.clone()));
            prop_assert!(!slot.encoded().contains('/'));
            let plug = NodeKey::plugin(p, k);
            if plug.check().is_ok() {
                prop_assert_eq!(NodeKey::decode(&plug.encoded()), Ok(plug));
            }
        }

        #[test]
        fn decode_never_panics_and_is_canonical(s in any::<String>()) {
            if let Ok(k) = NodeKey::decode(&s) {
                prop_assert_eq!(k.encoded(), s.as_str());
            }
            let _ = decode_path(&s);
        }
    }
}
