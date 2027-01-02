//! Which identities a Replay-as (BK 1.1) sent an endpoint's request as, and
//! what each got. Saved with the project (design 9).

use std::collections::BTreeMap;

use crate::graph::world::component::Component;
use crate::graph::world::persist::Persistent;
use crate::graph::world::systems::Registry;

/// Most identities kept per endpoint; the oldest answer goes first.
pub const MAX_REACH: usize = 64;
/// Longest identity name kept, in bytes ([`crate::replay::identity::MAX_NAME`]
/// characters of up to 4 bytes).
const MAX_NAME_BYTES: usize = 4 * crate::replay::identity::MAX_NAME;

/// What one identity got the last time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Reached {
    /// The answer's status code.
    pub status: u16,
    /// Whether it was the same as the original answer; `None` when there
    /// was nothing whole to compare with.
    pub same: Option<bool>,
    /// When, in Unix milliseconds.
    pub at: i64,
}

/// The last answer an endpoint gave each identity, by the identity's name.
/// Names, statuses and dates only: never a header, a cookie or a value.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Reach {
    /// By identity name.
    pub by: BTreeMap<String, Reached>,
}

impl Reach {
    /// Notes that `name` got `reached`; an older answer never replaces a
    /// newer one.
    pub fn note(&mut self, name: &str, reached: Reached) {
        if name.is_empty() || name.len() > MAX_NAME_BYTES {
            return;
        }
        if self.by.get(name).is_some_and(|r| r.at > reached.at) {
            return;
        }
        self.by.insert(name.to_owned(), reached);
        self.trim();
    }

    fn trim(&mut self) {
        while self.by.len() > MAX_REACH {
            let oldest = self.by.iter().min_by_key(|(_, r)| r.at);
            let Some(name) = oldest.map(|(n, _)| n.clone()) else {
                break;
            };
            self.by.remove(&name);
        }
    }
}

impl Component for Reach {
    const NAME: &'static str = "reach";

    fn absorb(&mut self, other: Self) {
        for (name, r) in other.by {
            self.note(&name, r);
        }
    }
}

impl Persistent for Reach {
    const VERSION: u32 = 1;

    fn check(&self) -> Result<(), &'static str> {
        if self.by.len() > MAX_REACH {
            return Err("too many identities");
        }
        if self.by.keys().any(|n| n.is_empty() || n.len() > MAX_NAME_BYTES) {
            return Err("an identity name is empty or too long");
        }
        Ok(())
    }

    fn normalise(&mut self) {
        self.by.retain(|n, _| !n.is_empty() && n.len() <= MAX_NAME_BYTES);
        self.trim();
    }
}

/// Registers [`Reach`] as persistent.
pub(super) fn register(r: &mut Registry) {
    r.persistent::<Reach>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at: i64) -> Reached {
        Reached {
            status: 200,
            same: Some(true),
            at,
        }
    }

    #[test]
    fn the_newest_answer_stays_and_the_list_is_bounded() {
        let mut r = Reach::default();
        r.note("user", at(5));
        r.note("user", at(3));
        assert_eq!(r.by.get("user").map(|r| r.at), Some(5));
        for i in 0..200 {
            r.note(&format!("id{i}"), at(10 + i));
        }
        assert_eq!(r.by.len(), MAX_REACH);
        assert!(r.check().is_ok());
        assert!(r.by.contains_key("id199") && !r.by.contains_key("user"));
    }
}
