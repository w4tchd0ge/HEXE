//! Interaction filters and the client-side drain buffer.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::SystemTime;

use super::interaction::{Interaction, InteractionId, InteractionKind};
use super::payload::{Payload, PayloadId};

/// A composable predicate over interactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractionFilter {
    /// Matches everything.
    All,
    /// Matches nothing (e.g. a payload string that does not parse).
    Nothing,
    /// A single interaction id.
    Id(InteractionId),
    /// All interactions with one payload (custom data ignored).
    Payload(PayloadId),
    /// One interaction kind.
    Kind(InteractionKind),
    /// Interactions inside a time window (`from` inclusive, `to` exclusive;
    /// an open end is unbounded).
    Window {
        /// Lower bound (inclusive).
        from: Option<SystemTime>,
        /// Upper bound (exclusive).
        to: Option<SystemTime>,
    },
    /// All sub-filters match (empty = `All`).
    And(Vec<InteractionFilter>),
    /// Any sub-filter matches (empty = `Nothing`).
    Or(Vec<InteractionFilter>),
    /// The sub-filter does not match.
    Not(Box<InteractionFilter>),
}

impl InteractionFilter {
    /// By interaction id.
    pub fn by_id(id: impl Into<String>) -> Self {
        Self::Id(InteractionId::new(id))
    }

    /// By payload id.
    pub fn by_payload_id(id: PayloadId) -> Self {
        Self::Payload(id)
    }

    /// By payload string as injected (`label.domain`, `ip/label`, or bare
    /// label; case-insensitive). An unparseable string matches nothing.
    pub fn by_payload(payload: &str) -> Self {
        Payload::parse_any(payload).map_or(Self::Nothing, |(id, _)| Self::Payload(id))
    }

    /// By kind.
    pub fn by_kind(kind: InteractionKind) -> Self {
        Self::Kind(kind)
    }

    /// By time window (`from` inclusive, `to` exclusive).
    pub fn between(from: Option<SystemTime>, to: Option<SystemTime>) -> Self {
        Self::Window { from, to }
    }

    /// `self && other`.
    pub fn and(self, other: Self) -> Self {
        match self {
            Self::And(mut v) => {
                v.push(other);
                Self::And(v)
            }
            s => Self::And(vec![s, other]),
        }
    }

    /// `self || other`.
    pub fn or(self, other: Self) -> Self {
        match self {
            Self::Or(mut v) => {
                v.push(other);
                Self::Or(v)
            }
            s => Self::Or(vec![s, other]),
        }
    }

    /// `!self`.
    #[allow(clippy::should_implement_trait)]
    pub fn not(self) -> Self {
        Self::Not(Box::new(self))
    }

    /// Whether `i` matches.
    pub fn matches(&self, i: &Interaction) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            Self::Id(id) => i.id == *id,
            Self::Payload(p) => i.payload_id == *p,
            Self::Kind(k) => i.kind == *k,
            Self::Window { from, to } => {
                from.is_none_or(|f| i.at >= f) && to.is_none_or(|t| i.at < t)
            }
            Self::And(v) => v.iter().all(|f| f.matches(i)),
            Self::Or(v) => v.iter().any(|f| f.matches(i)),
            Self::Not(f) => !f.matches(i),
        }
    }
}

/// The client-side buffer behind the drain semantics of
/// [`super::OastClient::poll`] / [`super::OastClient::interactions`].
///
/// Backends push every freshly fetched batch in, then hand out either the
/// whole buffer or only the matching part. Arrival order is preserved, and
/// every interaction leaves the buffer exactly once.
#[derive(Debug, Default)]
pub struct InteractionBuffer {
    items: Mutex<VecDeque<Interaction>>,
}

impl InteractionBuffer {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Interaction>> {
        // A poisoned lock only means another thread panicked mid-push; the
        // deque itself is still structurally valid.
        self.items.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Appends a fetched batch.
    pub fn extend(&self, batch: impl IntoIterator<Item = Interaction>) {
        self.lock().extend(batch);
    }

    /// Removes and returns everything.
    pub fn drain_all(&self) -> Vec<Interaction> {
        self.lock().drain(..).collect()
    }

    /// Removes and returns the matching interactions; the rest stay buffered
    /// in their original order.
    pub fn drain_matching(&self, filter: &InteractionFilter) -> Vec<Interaction> {
        let mut items = self.lock();
        let (hit, keep): (VecDeque<_>, VecDeque<_>) =
            items.drain(..).partition(|i| filter.matches(i));
        *items = keep;
        hit.into()
    }

    /// Number of buffered interactions.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::interaction::{DnsDetails, DnsQueryType};
    use crate::oast::{IdGenerator, SecretKey, ServerLocation};
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn mk(id: &str, kind: InteractionKind, payload: &PayloadId, secs: u64) -> Interaction {
        Interaction {
            no_server_time: false,
            id: InteractionId::new(id),
            kind,
            at: at(secs),
            client_ip: "127.0.0.1".parse().unwrap(),
            client_port: 1,
            dns: (kind == InteractionKind::Dns).then(|| DnsDetails {
                qtype: DnsQueryType::A,
                raw_query: vec![],
            }),
            http: None,
            smtp: None,
            payload_id: payload.clone(),
            custom_data: None,
            server: None,
            provider: None,
        }
    }

    #[test]
    fn filters_compose() {
        let g = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        let p1 = g.next_id().unwrap();
        let p2 = g.next_id().unwrap();
        let a = mk("a", InteractionKind::Dns, &p1, 10);
        let b = mk("b", InteractionKind::Http, &p1, 20);
        let c = mk("c", InteractionKind::Dns, &p2, 30);
        let all = [&a, &b, &c];
        let ids = |f: &InteractionFilter| {
            all.iter()
                .filter(|i| f.matches(i))
                .map(|i| i.id.as_str().to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(ids(&InteractionFilter::All), ["a", "b", "c"]);
        assert!(ids(&InteractionFilter::Nothing).is_empty());
        assert_eq!(ids(&InteractionFilter::by_id("b")), ["b"]);
        assert_eq!(ids(&InteractionFilter::by_payload_id(p2.clone())), ["c"]);
        assert_eq!(
            ids(&InteractionFilter::by_kind(InteractionKind::Dns)),
            ["a", "c"]
        );
        assert_eq!(
            ids(&InteractionFilter::between(Some(at(20)), Some(at(30)))),
            ["b"]
        );
        assert_eq!(ids(&InteractionFilter::between(None, Some(at(20)))), ["a"]);
        assert_eq!(
            ids(&InteractionFilter::between(Some(at(20)), None)),
            ["b", "c"]
        );

        let dns_p1 = InteractionFilter::by_payload_id(p1.clone())
            .and(InteractionFilter::by_kind(InteractionKind::Dns));
        assert_eq!(ids(&dns_p1), ["a"]);
        let either = InteractionFilter::by_id("a").or(InteractionFilter::by_id("c"));
        assert_eq!(ids(&either), ["a", "c"]);
        assert_eq!(ids(&either.clone().not()), ["b"]);
        let three = InteractionFilter::by_kind(InteractionKind::Dns)
            .and(InteractionFilter::between(Some(at(15)), None))
            .and(InteractionFilter::by_payload_id(p2.clone()));
        assert!(matches!(&three, InteractionFilter::And(v) if v.len() == 3));
        assert_eq!(ids(&three), ["c"]);
        assert_eq!(ids(&InteractionFilter::And(vec![])), ["a", "b", "c"]);
        assert!(ids(&InteractionFilter::Or(vec![])).is_empty());
    }

    #[test]
    fn payload_string_filter() {
        let g = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        let p = Payload::new(
            g.next_id().unwrap(),
            Some("Mark"),
            Some(ServerLocation::new("oast.test")),
        )
        .unwrap();
        let i = mk("x", InteractionKind::Dns, p.id(), 1);
        assert!(InteractionFilter::by_payload(&p.to_string()).matches(&i));
        assert!(InteractionFilter::by_payload(&p.to_string().to_uppercase()).matches(&i));
        assert!(InteractionFilter::by_payload(&p.label()).matches(&i));
        assert!(InteractionFilter::by_payload(p.id().as_str()).matches(&i));
        assert_eq!(
            InteractionFilter::by_payload("garbage.oast.test"),
            InteractionFilter::Nothing
        );
        let other = Payload::new(g.next_id().unwrap(), None, None).unwrap();
        assert!(!InteractionFilter::by_payload(&other.to_string()).matches(&i));
    }

    #[test]
    fn buffer_partitioned_drain() {
        let g = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        let p = g.next_id().unwrap();
        let buf = InteractionBuffer::new();
        buf.extend(["a", "b", "c", "d"].iter().enumerate().map(|(n, id)| {
            let kind = if n % 2 == 0 {
                InteractionKind::Dns
            } else {
                InteractionKind::Http
            };
            mk(id, kind, &p, n as u64)
        }));
        let http = buf.drain_matching(&InteractionFilter::by_kind(InteractionKind::Http));
        assert_eq!(
            http.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["b", "d"]
        );
        assert_eq!(buf.len(), 2);
        assert!(buf
            .drain_matching(&InteractionFilter::by_kind(InteractionKind::Http))
            .is_empty());
        let rest = buf.drain_all();
        assert_eq!(
            rest.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(buf.is_empty());
    }
}
