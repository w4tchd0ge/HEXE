//! How one listing changes one directory: the merge rules, as a pure
//! function ([`plan`]) the store carries out.
//!
//! 1. A listing speaks for the **immediate children of one directory** and
//!    nothing else.
//! 2. Without a **baseline** (a complete listing of the directory by the
//!    same identity) nothing is marked: everything would be "new". A
//!    listing by another account is such a first listing too, because with
//!    access-based enumeration two accounts see different children.
//! 3. With a baseline the marks of the listing before are replaced: `+` in
//!    the listing and not in the baseline (or known as gone), `~` size or
//!    time differ (the old values are kept).
//! 4. Only a **complete** listing with nothing refused marks `−`, and only
//!    a child this identity could be expected to see: one a listing at or
//!    after the baseline had, or one this identity saw last (in a partial
//!    listing, say). A child only another account ever saw is not `−` for
//!    being absent. A partial listing (a cap cut it, a row was refused,
//!    the producer only proves presence) adds and updates and never
//!    removes.
//! 5. A `−` node stays, struck, until the next complete re-list of its
//!    folder; then it is hidden (kept as a record, no longer drawn). If it
//!    comes back it is `+`.
//! 6. A file that became a directory (or the reverse) is `+`, on the word
//!    of a **complete** listing only; what was under it is set aside, not
//!    deleted, and comes back with the old kind. In any other listing the
//!    entry is refused: a name with a line break can forge such a row.
//! 7. Two entries whose names fold to the same key: the first is kept,
//!    the second refused. Entries over the caller's room are refused.
//! 8. No rename detection (gone and new), no hashing.

use std::collections::{HashMap, HashSet};

use super::model::{valid_segment, Diff, Entry, EntryKind, RootKind, MAX_NAME};

/// Whether a known child is drawn, struck or hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// In the last listing.
    Live,
    /// Marked `−` by the last listing.
    Gone,
    /// Gone before that: kept as a record, not drawn.
    Hidden,
}

/// A child the store already holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// Its row.
    pub id: i64,
    /// Its folded name.
    pub key: String,
    /// Directory or file.
    pub kind: EntryKind,
    /// Size.
    pub size: Option<u64>,
    /// Time.
    pub mtime: Option<i64>,
    /// Drawn, struck or hidden.
    pub presence: Presence,
    /// A listing at or after the directory's baseline had it.
    pub since_baseline: bool,
    /// The listing that saw it last was by this listing's identity.
    pub same_identity: bool,
}

/// The mark an updated child gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// None (any older mark is cleared).
    None,
    /// `+`
    New,
    /// `~`
    Changed,
}

/// One write the store makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A child not known before: entry `entry` of the listing.
    Insert {
        /// Index into the listing's entries.
        entry: usize,
        /// Mark it `+`.
        new: bool,
    },
    /// A known child seen again.
    Update {
        /// Its row.
        id: i64,
        /// Index into the listing's entries.
        entry: usize,
        /// Its mark.
        mark: Mark,
        /// Its kind changed: the old node is set aside with what is under
        /// it.
        retyped: bool,
    },
    /// A known child the listing no longer has: `−`.
    Gone {
        /// Its row.
        id: i64,
    },
    /// A `−` child still missing: hidden.
    Hide {
        /// Its row.
        id: i64,
    },
}

/// What [`plan`] decided.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// The writes, at most one per child.
    pub steps: Vec<Step>,
    /// The counts.
    pub diff: Diff,
}

/// What [`plan`] is told about the listing besides its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    /// How names compare.
    pub kind: RootKind,
    /// The directory has a complete listing by this identity.
    pub baseline: bool,
    /// The listing claims to be the whole directory.
    pub complete: bool,
    /// How many new children may still be stored.
    pub room: usize,
}

/// Decides what listing `entries` changes about the children `known`.
pub fn plan(known: &[Known], entries: &[Entry], mode: Mode) -> Plan {
    let mut out = Plan::default();
    out.diff.first = !mode.baseline;
    let by_key: HashMap<&str, &Known> = known.iter().map(|k| (k.key.as_str(), k)).collect();
    let mut seen: HashSet<String> = HashSet::with_capacity(entries.len());
    let mut inserted = 0usize;
    for (i, e) in entries.iter().enumerate() {
        if !valid_segment(&e.name, MAX_NAME) {
            out.diff.refused = out.diff.refused.saturating_add(1);
            continue;
        }
        let key = mode.kind.fold(&e.name);
        if seen.contains(&key) {
            out.diff.refused = out.diff.refused.saturating_add(1);
            continue;
        }
        match by_key.get(key.as_str()) {
            Some(k) => {
                let back = k.presence != Presence::Live || !k.since_baseline;
                let retyped = k.kind != e.kind
                    && k.kind != EntryKind::Unknown
                    && e.kind != EntryKind::Unknown;
                let differs = k.size != e.size || k.mtime != e.mtime;
                let mark = if !mode.baseline {
                    Mark::None
                } else if back || retyped {
                    out.diff.new += 1;
                    Mark::New
                } else if differs {
                    out.diff.changed += 1;
                    Mark::Changed
                } else {
                    Mark::None
                };
                out.steps.push(Step::Update {
                    id: k.id,
                    entry: i,
                    mark,
                    retyped,
                });
            }
            None => {
                if inserted >= mode.room {
                    out.diff.refused = out.diff.refused.saturating_add(1);
                    continue;
                }
                inserted += 1;
                if mode.baseline {
                    out.diff.new += 1;
                }
                out.steps.push(Step::Insert {
                    entry: i,
                    new: mode.baseline,
                });
            }
        }
        seen.insert(key);
    }
    if !mode.complete || out.diff.refused > 0 {
        // Not provably the whole folder: no entry may replace one of
        // another kind.
        let before = out.steps.len();
        out.steps
            .retain(|s| !matches!(s, Step::Update { retyped: true, .. }));
        let dropped = u32::try_from(before - out.steps.len()).unwrap_or(u32::MAX);
        out.diff.refused = out.diff.refused.saturating_add(dropped);
        if mode.baseline {
            out.diff.new = out.diff.new.saturating_sub(dropped);
        }
    } else {
        for k in known {
            if seen.contains(&k.key) {
                continue;
            }
            match k.presence {
                Presence::Live if k.same_identity || (mode.baseline && k.since_baseline) => {
                    out.diff.gone += 1;
                    out.steps.push(Step::Gone { id: k.id });
                }
                // Nothing says this identity ever saw it.
                Presence::Live => {}
                Presence::Gone => out.steps.push(Step::Hide { id: k.id }),
                Presence::Hidden => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    fn entry() -> impl Strategy<Value = Entry> {
        (
            // Few distinct names, so listings overlap; some hostile.
            prop_oneof![
                8 => "[a-dA-D]{1,2}",
                1 => Just("..".to_owned()),
                1 => Just("a\\b".to_owned()),
                1 => Just("x\ny".to_owned()),
            ],
            prop_oneof![Just(EntryKind::Dir), Just(EntryKind::File)],
            proptest::option::of(0u64..4),
            proptest::option::of(0i64..4),
        )
            .prop_map(|(name, kind, size, mtime)| Entry {
                name,
                kind,
                size,
                mtime,
            })
    }

    fn known() -> impl Strategy<Value = Vec<Known>> {
        proptest::collection::btree_map(
            "[a-d]{1,2}",
            (
                prop_oneof![Just(EntryKind::Dir), Just(EntryKind::File)],
                proptest::option::of(0u64..4),
                proptest::option::of(0i64..4),
                prop_oneof![
                    Just(Presence::Live),
                    Just(Presence::Gone),
                    Just(Presence::Hidden)
                ],
                any::<bool>(),
                any::<bool>(),
            ),
            0..8,
        )
        .prop_map(|m| {
            m.into_iter()
                .enumerate()
                .map(
                    |(i, (key, (kind, size, mtime, presence, since, same)))| Known {
                        id: i as i64 + 1,
                        key,
                        kind,
                        size,
                        mtime,
                        presence,
                        since_baseline: since,
                        same_identity: same,
                    },
                )
                .collect()
        })
    }

    fn mode() -> impl Strategy<Value = Mode> {
        (any::<bool>(), any::<bool>(), 0usize..6).prop_map(|(baseline, complete, room)| Mode {
            kind: RootKind::SmbShare,
            baseline,
            complete,
            room,
        })
    }

    /// The children after carrying `plan` out, as the store would.
    fn carry(known: &[Known], entries: &[Entry], p: &Plan) -> Vec<Known> {
        let mut out = known.to_vec();
        let mut next = known.iter().map(|k| k.id).max().unwrap_or(0) + 1;
        for s in &p.steps {
            match s {
                Step::Insert { entry, .. } => {
                    let e = &entries[*entry];
                    out.push(Known {
                        id: next,
                        key: RootKind::SmbShare.fold(&e.name),
                        kind: e.kind,
                        size: e.size,
                        mtime: e.mtime,
                        presence: Presence::Live,
                        since_baseline: true,
                        same_identity: true,
                    });
                    next += 1;
                }
                Step::Update { id, entry, .. } => {
                    let e = &entries[*entry];
                    let k = out.iter_mut().find(|k| k.id == *id).unwrap();
                    k.kind = e.kind;
                    k.size = e.size;
                    k.mtime = e.mtime;
                    k.presence = Presence::Live;
                    k.since_baseline = true;
                    k.same_identity = true;
                }
                Step::Gone { id } => {
                    out.iter_mut().find(|k| k.id == *id).unwrap().presence = Presence::Gone;
                }
                Step::Hide { id } => {
                    out.iter_mut().find(|k| k.id == *id).unwrap().presence = Presence::Hidden;
                }
            }
        }
        out
    }

    proptest! {
        #[test]
        fn a_plan_touches_each_child_once_and_keeps_names_unique(
            known in known(),
            entries in proptest::collection::vec(entry(), 0..12),
            mode in mode(),
        ) {
            let p = plan(&known, &entries, mode);
            let mut ids = HashSet::new();
            let mut inserts = 0;
            for s in &p.steps {
                match s {
                    Step::Insert { entry, new } => {
                        inserts += 1;
                        prop_assert!(valid_segment(&entries[*entry].name, MAX_NAME));
                        prop_assert_eq!(*new, mode.baseline);
                    }
                    Step::Update { id, .. } | Step::Gone { id } | Step::Hide { id } => {
                        prop_assert!(ids.insert(*id), "child {} touched twice", id);
                    }
                }
            }
            prop_assert!(inserts <= mode.room);
            let after = carry(&known, &entries, &p);
            let keys: HashSet<&str> = after.iter().map(|k| k.key.as_str()).collect();
            prop_assert_eq!(keys.len(), after.len());
            // Nothing is ever removed.
            prop_assert!(after.len() >= known.len());
        }

        #[test]
        fn only_a_complete_listing_with_nothing_refused_marks_gone_and_only_what_it_could_see(
            known in known(),
            entries in proptest::collection::vec(entry(), 0..12),
            mode in mode(),
        ) {
            let p = plan(&known, &entries, mode);
            let removes = p
                .steps
                .iter()
                .any(|s| matches!(s, Step::Gone { .. } | Step::Hide { .. }));
            if !mode.complete || p.diff.refused > 0 {
                prop_assert!(!removes);
                prop_assert_eq!(p.diff.gone, 0);
                let retypes = p
                    .steps
                    .iter()
                    .any(|s| matches!(s, Step::Update { retyped: true, .. }));
                prop_assert!(!retypes);
            }
            for s in &p.steps {
                if let Step::Gone { id } = s {
                    let k = known.iter().find(|k| k.id == *id).unwrap();
                    prop_assert_eq!(k.presence, Presence::Live);
                    prop_assert!(k.same_identity || (mode.baseline && k.since_baseline));
                }
            }
            if !mode.baseline {
                prop_assert_eq!((p.diff.new, p.diff.changed), (0, 0));
                prop_assert!(p.diff.first);
            }
        }

        #[test]
        fn the_same_listing_twice_changes_nothing_the_second_time(
            known in known(),
            entries in proptest::collection::vec(entry(), 0..12),
        ) {
            let mode = Mode { kind: RootKind::SmbShare, baseline: true, complete: true, room: 64 };
            let first = plan(&known, &entries, mode);
            let after = carry(&known, &entries, &first);
            let second = plan(&after, &entries, mode);
            prop_assert_eq!(
                (second.diff.new, second.diff.gone, second.diff.changed),
                (0, 0, 0)
            );
            // The second pass only hides what the first marked gone.
            let quiet = second
                .steps
                .iter()
                .all(|s| !matches!(s, Step::Gone { .. } | Step::Insert { .. }));
            prop_assert!(quiet);
        }
    }

    fn f(name: &str, size: u64, mtime: i64) -> Entry {
        Entry {
            name: name.to_owned(),
            kind: EntryKind::File,
            size: Some(size),
            mtime: Some(mtime),
        }
    }

    fn k(id: i64, key: &str, size: u64, mtime: i64, presence: Presence) -> Known {
        Known {
            id,
            key: key.to_owned(),
            kind: EntryKind::File,
            size: Some(size),
            mtime: Some(mtime),
            presence,
            since_baseline: true,
            same_identity: true,
        }
    }

    const RELIST: Mode = Mode {
        kind: RootKind::SmbShare,
        baseline: true,
        complete: true,
        room: 100,
    };

    #[test]
    fn a_relist_marks_each_kind_and_folds_case() {
        let known = [
            k(1, "a", 1, 1, Presence::Live),
            k(2, "b", 2, 2, Presence::Live),
            k(3, "c", 3, 3, Presence::Live),
            k(4, "old", 1, 1, Presence::Gone),
            k(5, "back", 1, 1, Presence::Gone),
        ];
        let entries = [f("A", 1, 1), f("b", 9, 5), f("d", 4, 4), f("back", 1, 1)];
        let p = plan(&known, &entries, RELIST);
        assert_eq!(
            p.steps,
            vec![
                Step::Update {
                    id: 1,
                    entry: 0,
                    mark: Mark::None,
                    retyped: false
                },
                Step::Update {
                    id: 2,
                    entry: 1,
                    mark: Mark::Changed,
                    retyped: false
                },
                Step::Insert {
                    entry: 2,
                    new: true
                },
                Step::Update {
                    id: 5,
                    entry: 3,
                    mark: Mark::New,
                    retyped: false
                },
                Step::Gone { id: 3 },
                Step::Hide { id: 4 },
            ]
        );
        assert_eq!((p.diff.new, p.diff.gone, p.diff.changed), (2, 1, 1));
    }

    /// What only another account saw is not gone for this one; what this
    /// account saw in a cut listing is, at its first complete one; and a
    /// child the baseline did not have is `+` when it shows up.
    #[test]
    fn gone_is_only_what_this_identity_could_see() {
        let other = Known {
            since_baseline: false,
            same_identity: false,
            ..k(1, "theirs", 1, 1, Presence::Live)
        };
        let cut = Known {
            since_baseline: false,
            ..k(2, "mine", 1, 1, Presence::Live)
        };
        let first = Mode {
            baseline: false,
            ..RELIST
        };
        let p = plan(&[other.clone(), cut.clone()], &[], first);
        assert_eq!(p.steps, vec![Step::Gone { id: 2 }]);
        assert_eq!((p.diff.new, p.diff.gone, p.diff.changed), (0, 1, 0));
        let p = plan(std::slice::from_ref(&other), &[], RELIST);
        assert_eq!(p.steps, vec![]);
        let p = plan(&[other], &[f("theirs", 1, 1)], RELIST);
        assert_eq!(
            p.steps,
            vec![Step::Update {
                id: 1,
                entry: 0,
                mark: Mark::New,
                retyped: false
            }]
        );
    }

    #[test]
    fn a_duplicate_or_a_full_store_refuses_and_then_nothing_is_gone() {
        let known = [
            k(1, "a", 1, 1, Presence::Live),
            k(2, "b", 1, 1, Presence::Live),
        ];
        let p = plan(&known, &[f("a", 1, 1), f("A", 2, 2)], RELIST);
        assert_eq!(p.diff.refused, 1);
        assert_eq!(p.diff.gone, 0);
        let p = plan(
            &known,
            &[f("a", 1, 1), f("n", 2, 2)],
            Mode { room: 0, ..RELIST },
        );
        assert_eq!((p.diff.refused, p.diff.gone, p.diff.new), (1, 0, 0));
    }

    #[test]
    fn a_file_that_became_a_directory_is_new_and_retyped() {
        let known = [k(1, "a", 1, 1, Presence::Live)];
        let dir = Entry {
            kind: EntryKind::Dir,
            ..f("a", 1, 1)
        };
        let p = plan(&known, &[dir], RELIST);
        assert_eq!(
            p.steps,
            vec![Step::Update {
                id: 1,
                entry: 0,
                mark: Mark::New,
                retyped: true
            }]
        );
    }
}
