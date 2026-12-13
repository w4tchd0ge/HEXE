//! SC3 review: late listeners are capped, stop at shutdown and when their
//! task is deleted.

use super::{Scans, MAX_LISTENERS};
use hexe_core::scanner::ScanId;

fn ids(n: usize) -> Vec<ScanId> {
    (0..n).map(|_| ScanId::generate()).collect()
}

#[test]
fn past_the_cap_the_oldest_listener_is_stopped() {
    let scans = Scans::default();
    let id = ids(MAX_LISTENERS + 1);
    let first = scans.add_listener(id[0].clone());
    let rest: Vec<_> = id[1..MAX_LISTENERS]
        .iter()
        .map(|s| scans.add_listener(s.clone()))
        .collect();
    assert_eq!(scans.listening(), MAX_LISTENERS);
    assert!(!first.is_cancelled());
    let newest = scans.add_listener(id[MAX_LISTENERS].clone());
    assert!(first.is_cancelled(), "the oldest listener goes first");
    assert!(rest.iter().all(|t| !t.is_cancelled()));
    assert!(!newest.is_cancelled());
    assert_eq!(scans.listening(), MAX_LISTENERS);
}

#[test]
fn shutdown_stops_every_listener() {
    let scans = Scans::default();
    let id = ids(2);
    let a = scans.add_listener(id[0].clone());
    let b = scans.add_listener(id[1].clone());
    scans.cancel_all();
    assert!(a.is_cancelled() && b.is_cancelled());
}

#[test]
fn a_deleted_task_stops_its_listener_only() {
    let scans = Scans::default();
    let id = ids(2);
    let gone = scans.add_listener(id[0].clone());
    let kept = scans.add_listener(id[1].clone());
    scans.drop_listeners(|s| *s == id[1]);
    assert!(gone.is_cancelled());
    assert!(!kept.is_cancelled());
    scans.remove_listener(&id[1]);
    assert_eq!(scans.listening(), 0);
}
