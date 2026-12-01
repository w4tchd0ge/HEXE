//! WebSockets (B5): the frame codec, `permessage-deflate` decoding and the
//! records the proxy emits for every relayed message.
//!
//! # Byte fidelity
//!
//! The proxy relays WebSocket frames with a hand-rolled codec
//! ([`frame`]) rather than `tokio-tungstenite`: it reads only each frame's
//! header, then forwards the frame's bytes exactly as received (same
//! fragmentation, same masking keys, same RSV bits) while recording them.
//! A library that decodes into messages and re-encodes them would change
//! all of that, and would refuse the malformed frames a tester may want to
//! send on purpose. Only a message the user edits in the intercept queue is
//! re-framed (one frame, a fresh masking key towards the server).
//!
//! # Compression
//!
//! `permessage-deflate` frames are relayed compressed and decoded for
//! display only ([`deflate::Inflater`]). Editing or dropping a compressed
//! message would desynchronise the peers' shared LZ77 window, so when
//! WebSocket interception is switched on for a connection's scope the proxy
//! strips the compression offer from the handshake instead
//! ([`deflate::strip_deflate_offer`]); connections that negotiated it anyway
//! (interception switched on later) only offer compressed messages for
//! interception when that direction has no context takeover, and an edit
//! is then sent uncompressed (RFC 7692 allows uncompressed messages).
//!
//! # Bounds
//!
//! - A message is buffered (for intercept) or recorded up to
//!   [`WsConfig::max_message`] bytes; beyond that it is streamed frame by
//!   frame, recorded truncated and never intercepted. A header claiming an
//!   absurd length costs nothing until the bytes arrive.
//! - Recorded messages charge a shared [`WsBudget`] until the history has
//!   stored them; when it is spent, the relays stop reading (TCP pushes
//!   back on the peers) instead of queueing without bound.
//! - The history keeps at most
//!   [`StoreOptions::ws_max_messages`](crate::history::StoreOptions::ws_max_messages)
//!   per connection, dropping the oldest and counting them.

pub mod deflate;
pub mod frame;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use bytes::Bytes;
use tokio::sync::Notify;

use crate::proxy::ExchangeId;

/// Which way a message travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WsDirection {
    /// Client → server.
    ToServer,
    /// Server → client.
    ToClient,
}

impl WsDirection {
    /// Stored tag: `to-server` / `to-client`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToServer => "to-server",
            Self::ToClient => "to-client",
        }
    }

    /// Parses a stored tag.
    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "to-server" => Some(Self::ToServer),
            "to-client" => Some(Self::ToClient),
            _ => None,
        }
    }

    /// An arrow for tables: `→` to the server, `←` to the client.
    pub const fn arrow(self) -> &'static str {
        match self {
            Self::ToServer => "→",
            Self::ToClient => "←",
        }
    }
}

/// A frame opcode (RFC 6455 §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Opcode {
    /// `0x0`.
    Continuation,
    /// `0x1`.
    Text,
    /// `0x2`.
    Binary,
    /// `0x8`.
    Close,
    /// `0x9`.
    Ping,
    /// `0xA`.
    Pong,
    /// `0x3`–`0x7`, `0xB`–`0xF`.
    Reserved(u8),
}

impl Opcode {
    /// From the low four bits of the first header byte.
    pub fn from_u8(v: u8) -> Self {
        match v & 0x0f {
            0x0 => Self::Continuation,
            0x1 => Self::Text,
            0x2 => Self::Binary,
            0x8 => Self::Close,
            0x9 => Self::Ping,
            0xa => Self::Pong,
            other => Self::Reserved(other),
        }
    }

    /// The four-bit value.
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Continuation => 0x0,
            Self::Text => 0x1,
            Self::Binary => 0x2,
            Self::Close => 0x8,
            Self::Ping => 0x9,
            Self::Pong => 0xa,
            Self::Reserved(v) => v & 0x0f,
        }
    }

    /// Close, Ping, Pong and reserved control opcodes (`0x8`–`0xF`).
    pub fn is_control(self) -> bool {
        self.as_u8() >= 0x8
    }

    /// Display name: `text`, `binary`, `close`, `ping`, `pong`, `cont`,
    /// `0x3`.
    pub fn name(self) -> String {
        match self {
            Self::Continuation => "cont".into(),
            Self::Text => "text".into(),
            Self::Binary => "binary".into(),
            Self::Close => "close".into(),
            Self::Ping => "ping".into(),
            Self::Pong => "pong".into(),
            Self::Reserved(v) => format!("{v:#x}"),
        }
    }
}

/// WebSocket relay settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsConfig {
    /// Parse and record WebSocket traffic after a `101`; off means raw
    /// tunnels, as before B5.
    pub enabled: bool,
    /// Largest message buffered for intercept and recorded in full;
    /// larger ones are streamed and recorded truncated.
    pub max_message: usize,
    /// Recorded bytes not yet stored, across every connection, before the
    /// relays stop reading.
    pub max_in_flight: usize,
}

impl Default for WsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_message: 16 * 1024 * 1024,
            max_in_flight: 64 * 1024 * 1024,
        }
    }
}

/// One recorded WebSocket message (a data message, reassembled from its
/// fragments, or a single control or anomalous frame).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsMessage {
    /// The upgrade exchange this connection came from.
    pub exchange: ExchangeId,
    /// Per-connection sequence number (both directions, from 0).
    pub seq: u64,
    /// Which way it went.
    pub direction: WsDirection,
    /// When its last frame was relayed (or it was dropped).
    pub time: SystemTime,
    /// Opcode of the first frame.
    pub opcode: Opcode,
    /// Total payload length on the wire (all fragments, compressed size).
    pub wire_len: u64,
    /// Frames as relayed (header and masked payload), up to the cap. For
    /// an edited message, the frame hexe sent instead.
    pub raw: Bytes,
    /// Application data: unmasked, reassembled and, if compressed and
    /// decodable, decompressed. Up to the cap.
    pub payload: Bytes,
    /// The message had RSV1 (`permessage-deflate`) set.
    pub compressed: bool,
    /// `payload` is a decoded view of compressed data.
    pub decoded: bool,
    /// `raw`/`payload` were cut at the cap.
    pub truncated: bool,
    /// Edited in the intercept queue.
    pub edited: bool,
    /// Dropped in the intercept queue (nothing was relayed).
    pub dropped: bool,
    /// The payload as received, when `edited`.
    pub original: Option<Bytes>,
    /// Protocol violations or decode failures, for display.
    pub note: Option<String>,
    /// Backpressure charge, released when the last copy is dropped.
    pub charge: WsCharge,
}

/// A WebSocket relay finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsClosed {
    /// The upgrade exchange.
    pub exchange: ExchangeId,
    /// When.
    pub time: SystemTime,
    /// Messages relayed (and recorded) on the connection.
    pub messages: u64,
    /// Why it ended abnormally, if it did.
    pub error: Option<String>,
}

/// Shared backpressure for recorded messages (see the module docs).
#[derive(Clone)]
pub struct WsBudget {
    inner: Arc<BudgetInner>,
}

struct BudgetInner {
    cap: usize,
    used: Mutex<usize>,
    freed: Notify,
}

impl fmt::Debug for WsBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsBudget")
            .field("cap", &self.inner.cap)
            .field("used", &self.used())
            .finish()
    }
}

impl WsBudget {
    /// A budget of `cap` bytes.
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::new(BudgetInner {
                cap,
                used: Mutex::new(0),
                freed: Notify::new(),
            }),
        }
    }

    /// Bytes charged right now.
    pub fn used(&self) -> usize {
        *self
            .inner
            .used
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Charges `n` bytes, waiting while the budget is spent. A charge
    /// larger than the whole budget proceeds once nothing else is charged,
    /// so it cannot wait forever.
    pub async fn charge(&self, n: usize) -> WsCharge {
        loop {
            let freed = self.inner.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            {
                let mut used = self
                    .inner
                    .used
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if *used == 0 || used.saturating_add(n) <= self.inner.cap {
                    *used = used.saturating_add(n);
                    return WsCharge {
                        inner: Some(Arc::new(ChargeInner {
                            budget: self.inner.clone(),
                            n,
                        })),
                    };
                }
            }
            freed.await;
        }
    }
}

/// Bytes held against a [`WsBudget`]; cloning shares the charge, dropping
/// the last clone releases it.
#[derive(Clone, Default)]
pub struct WsCharge {
    inner: Option<Arc<ChargeInner>>,
}

struct ChargeInner {
    budget: Arc<BudgetInner>,
    n: usize,
}

impl Drop for ChargeInner {
    fn drop(&mut self) {
        {
            let mut used = self
                .budget
                .used
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *used = used.saturating_sub(self.n);
        }
        self.budget.freed.notify_waiters();
    }
}

impl WsCharge {
    /// A charge against no budget (tests, replays).
    pub fn none() -> Self {
        Self::default()
    }
}

impl fmt::Debug for WsCharge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WsCharge({})", self.inner.as_ref().map_or(0, |c| c.n))
    }
}

/// Charges never make two messages differ.
impl PartialEq for WsCharge {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for WsCharge {}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::time::Duration;

    #[test]
    fn opcode_round_trip() {
        for v in 0..16u8 {
            assert_eq!(Opcode::from_u8(v).as_u8(), v);
        }
        assert!(Opcode::Ping.is_control() && !Opcode::Text.is_control());
        assert_eq!(Opcode::Reserved(0xb).name(), "0xb");
        assert_eq!(
            WsDirection::from_db(WsDirection::ToClient.as_str()),
            Some(WsDirection::ToClient)
        );
    }

    #[tokio::test]
    async fn budget_waits_until_charges_drop() {
        let b = WsBudget::new(10);
        let a = b.charge(8).await;
        let a2 = a.clone();
        let waiter = tokio::spawn({
            let b = b.clone();
            async move { b.charge(5).await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished());
        drop(a);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished(), "a clone still holds the charge");
        drop(a2);
        let c = tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(b.used(), 5);
        drop(c);
        assert_eq!(b.used(), 0);
        // Oversized charges pass when nothing else is held.
        let big = b.charge(100).await;
        assert_eq!(b.used(), 100);
        drop(big);
    }
}
