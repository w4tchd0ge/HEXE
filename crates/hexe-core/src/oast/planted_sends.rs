//! The requests with a payload that no link tells of yet: those still on
//! their way, those that ended and are not written, and those that leave no
//! history row at all (a cancelled cast). A hit that may belong to one of
//! them must not be put down to an older request
//! (`docs/ux/signals.md` §4). Kept in memory, for this session.

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::RangeInclusive;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::oast::PayloadId;

/// Most sends remembered; what is forgotten past it still counts as a doubt
/// about every payload ([`Unlinked::lost`]).
const MAX_SENDS: usize = 16_384;

/// One request that carried one payload.
#[derive(Debug)]
struct Sent {
    payload: PayloadId,
    /// [`fingerprint`] of the request.
    print: u64,
    started: SystemTime,
    /// When it was over.
    over: Option<SystemTime>,
    /// The upstream proxy or the target refused it (407).
    refused: bool,
}

/// The sends one history row stands for ([`Sends::of_row`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RowSends {
    /// All of them.
    pub ids: Vec<u64>,
    /// Those that were not refused.
    pub taken: Vec<u64>,
    /// When the first of them went out.
    pub at: Option<SystemTime>,
}

impl RowSends {
    /// Every one of them was refused.
    pub fn refused(&self) -> bool {
        !self.ids.is_empty() && self.taken.is_empty()
    }
}

/// The register.
#[derive(Debug, Default)]
pub(super) struct Sends(Mutex<State>);

#[derive(Debug, Default)]
struct State {
    next: u64,
    open: BTreeMap<u64, Sent>,
    lost: Option<RangeInclusive<SystemTime>>,
}

/// When requests with a payload went out that no link tells of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unlinked {
    /// Payload and start.
    sent: Vec<(PayloadId, SystemTime)>,
    /// Sends of any payload that were forgotten: first and last start.
    lost: Option<RangeInclusive<SystemTime>>,
}

impl Unlinked {
    /// One such request (tests).
    pub fn one(payload: PayloadId, at: SystemTime) -> Self {
        Self {
            sent: vec![(payload, at)],
            lost: None,
        }
    }

    /// The times at which `payload` may have been sent without a link.
    pub fn of(&self, payload: &PayloadId) -> Vec<RangeInclusive<SystemTime>> {
        let own = self.sent.iter().filter(|(p, _)| p == payload);
        own.map(|(_, at)| *at..=*at)
            .chain(self.lost.clone())
            .collect()
    }
}

impl Sends {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `request` with `payloads` goes out at `at`.
    pub fn begin(
        &self,
        payloads: impl IntoIterator<Item = PayloadId>,
        request: &[u8],
        at: SystemTime,
    ) -> Vec<u64> {
        let print = fingerprint(request);
        let mut s = self.lock();
        let mut ids = Vec::new();
        for payload in payloads {
            let id = s.next;
            s.next = s.next.wrapping_add(1);
            s.open.insert(
                id,
                Sent {
                    payload,
                    print,
                    started: at,
                    over: None,
                    refused: false,
                },
            );
            ids.push(id);
        }
        while s.open.len() > MAX_SENDS {
            let Some((_, gone)) = s.open.pop_first() else {
                break;
            };
            let at = gone.started;
            s.lost = Some(match s.lost.take() {
                Some(r) => at.min(*r.start())..=at.max(*r.end()),
                None => at..=at,
            });
        }
        ids
    }

    /// The sends `ids` were over at `at`.
    pub fn end(&self, ids: &[u64], at: SystemTime) {
        let mut s = self.lock();
        for id in ids {
            if let Some(send) = s.open.get_mut(id) {
                send.over = Some(at);
            }
        }
    }

    /// The sends the history row of `request`, started at `started_ms`,
    /// stands for: a request may have waited in Intercept, so their time is
    /// the one that counts. Retries share
    /// one row and come one after the other; an equal request that went out
    /// meanwhile is another one. `pending`: the row's exchange still runs.
    /// `dated_late`: the sender dates its rows when the answer is in.
    pub fn of_row(
        &self,
        payload: &PayloadId,
        request: &[u8],
        started_ms: i64,
        pending: bool,
        dated_late: bool,
    ) -> RowSends {
        let print = fingerprint(request);
        let from = UNIX_EPOCH
            .checked_add(Duration::from_millis(
                u64::try_from(started_ms).unwrap_or(0),
            ))
            .unwrap_or(UNIX_EPOCH);
        let s = self.lock();
        let mine: Vec<(u64, &Sent)> = s
            .open
            .iter()
            .filter(|(_, x)| x.print == print && x.payload == *payload)
            .map(|(id, x)| (*id, x))
            .collect();
        let since: Vec<_> = mine
            .iter()
            .filter(|(_, x)| x.started >= from)
            .copied()
            .collect();
        // A finished row's own send is over, but for an exchange that goes
        // on as a WebSocket.
        let own = since.iter().position(|(_, x)| x.over.is_none() == pending);
        let mut found: Vec<(u64, &Sent)> = Vec::new();
        for (id, x) in since.get(own.unwrap_or(0)..).unwrap_or_default() {
            let next = match found.last() {
                None => true,
                Some((_, before)) => before.over.is_some_and(|end| end <= x.started),
            };
            if next {
                found.push((*id, x));
            }
        }
        if found.is_empty() && dated_late {
            found.extend(mine.iter().rfind(|(_, x)| x.over.is_some()));
        }
        let taken = found.iter().filter(|(_, x)| !x.refused);
        RowSends {
            at: found.iter().map(|(_, x)| x.started).min(),
            taken: taken.map(|(id, _)| *id).collect(),
            ids: found.into_iter().map(|(id, _)| id).collect(),
        }
    }

    /// The sends `ids` were refused (407): they may not have reached their
    /// target.
    pub fn refused(&self, ids: &[u64]) {
        let mut s = self.lock();
        for id in ids {
            if let Some(send) = s.open.get_mut(id) {
                send.refused = true;
            }
        }
    }

    /// It is not known any more what the links up to `at` are worth: a doubt
    /// about every payload.
    pub fn doubt_all(&self, at: SystemTime) {
        let mut s = self.lock();
        let end = s.lost.take().map_or(at, |r| at.max(*r.end()));
        s.lost = Some(UNIX_EPOCH..=end);
    }

    /// Links tell of the sends `ids` now.
    pub fn linked(&self, ids: &[u64]) {
        let mut s = self.lock();
        for id in ids {
            s.open.remove(id);
        }
    }

    /// What no link tells of now.
    pub fn unlinked(&self) -> Unlinked {
        let s = self.lock();
        Unlinked {
            sent: s
                .open
                .values()
                .map(|x| (x.payload.clone(), x.started))
                .collect(),
            lost: s.lost.clone(),
        }
    }
}

/// What a request and its history row have in common whatever protocol it
/// went over: the method and the target.
fn fingerprint(request: &[u8]) -> u64 {
    let line = request
        .split(|b| matches!(b, b'\r' | b'\n'))
        .next()
        .unwrap_or_default();
    let mut words = line.split(|b| *b == b' ');
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (words.next(), words.next()).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the register forgets stays a doubt about every payload.
    #[test]
    fn a_full_register_does_not_become_certain() {
        let id = |n: u32| PayloadId::parse(&format!("c58bduhe008dovpvhvugmz6kfa5g{n:05}")).unwrap();
        let at = |n: u64| UNIX_EPOCH + Duration::from_secs(n);
        let sends = Sends::default();
        for n in 0..MAX_SENDS as u64 + 3 {
            sends.begin([id(1)], b"GET / HTTP/1.1", at(n));
        }
        let all = sends.unlinked();
        assert_eq!(all.sent.len(), MAX_SENDS);
        assert_eq!(all.of(&id(2)), [at(0)..=at(2)]);
    }

    /// Two equal requests at once are two; a row takes only its own.
    #[test]
    fn an_equal_request_meanwhile_is_not_a_retry() {
        let id = PayloadId::parse("c58bduhe008dovpvhvugmz6kfa5g00001").unwrap();
        let at = |n: u64| UNIX_EPOCH + Duration::from_secs(n);
        let raw = b"GET / HTTP/1.1";
        let sends = Sends::default();
        let long = sends.begin([id.clone()], raw, at(10));
        let short = sends.begin([id.clone()], raw, at(11));
        sends.end(&short, at(12));
        // The pending row of the first.
        let row = sends.of_row(&id, raw, 10_000, true, true);
        assert_eq!((row.ids, row.at), (long.clone(), Some(at(10))));
        sends.end(&long, at(20));
        let retry = sends.begin([id.clone()], raw, at(21));
        sends.end(&retry, at(22));
        let row = sends.of_row(&id, raw, 10_000, false, false);
        assert_eq!((row.ids, row.at), (vec![long[0], retry[0]], Some(at(10))));
        // The second is still in doubt until its own row.
        let row = sends.of_row(&id, raw, 11_000, false, false);
        assert_eq!(row.ids, [short[0], retry[0]]);
    }

    /// A request in HTTP/2 form and the row of what was sent are one.
    #[test]
    fn the_fingerprint_is_the_same_over_both_protocols() {
        let h1 = fingerprint(b"POST /a?b=c HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!(
            h1,
            fingerprint(b"POST /a?b=c HTTP/2\r\nhost: x\r\n\r\nbody")
        );
        assert_ne!(h1, fingerprint(b"POST /a?b=d HTTP/1.1\r\n\r\n"));
        let _ = fingerprint(b"");
    }
}
