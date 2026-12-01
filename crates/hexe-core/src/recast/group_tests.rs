//! Q3: the group model on `RecastSet` (add, move, remove, reorder, rename,
//! the one-group rule, close-tab removal, bounds) and its serde form
//! (round trip, a version-1 set, repairs on load), plus the tab's
//! original bytes.

use super::group::{CaptureDef, CaptureWhere, GroupError, GroupMode, MAX_GROUPS, MAX_MEMBERS};
use super::{RecastSet, RecastTab, TabId};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

fn t() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

fn req(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes())
}

fn set_with(n: usize) -> (RecastSet, Vec<TabId>) {
    let mut set = RecastSet::new();
    let ids = (0..n)
        .map(|i| set.open_message(req(&format!("/{i}")), t()))
        .collect();
    (set, ids)
}

fn members(set: &RecastSet, g: super::GroupId) -> Vec<TabId> {
    set.group(g)
        .map(|g| g.members().iter().map(|m| m.tab).collect())
        .unwrap_or_default()
}

#[test]
fn a_new_group_is_named_and_defaults_to_one_connection() {
    let mut set = RecastSet::new();
    let a = set.new_group(None, GroupMode::default()).unwrap();
    let b = set.new_group(Some("  "), GroupMode::AtOnce).unwrap();
    assert_eq!(set.group(a).map(|g| g.name()), Some("Group 1"));
    assert_eq!(set.group(b).map(|g| g.name()), Some("Group 2"));
    assert_eq!(
        set.group(a).map(|g| g.mode()),
        Some(GroupMode::SequenceOneConnection)
    );
    assert!(set.group(a).is_some_and(|g| g.shared_cookies()));
}

#[test]
fn add_move_remove_reorder_and_rename() {
    let (mut set, ids) = set_with(3);
    let g = set
        .new_group(Some("login flow"), GroupMode::default())
        .unwrap();
    for id in &ids {
        assert_eq!(set.add_to_group(g, *id), Ok(None));
    }
    assert_eq!(members(&set, g), ids);
    assert!(set.move_member(ids[2], -2));
    assert_eq!(members(&set, g), vec![ids[2], ids[0], ids[1]]);
    assert!(!set.move_member(ids[2], -1), "already first");
    assert!(set.move_member(ids[2], 99));
    assert_eq!(members(&set, g), ids);
    assert!(set.rename_group(g, "checkout"));
    assert_eq!(set.group(g).map(|g| g.name()), Some("checkout"));
    assert_eq!(set.remove_from_group(ids[1]), Some(g));
    assert_eq!(members(&set, g), vec![ids[0], ids[2]]);
    assert!(set.tab(ids[1]).is_some(), "the tab stays open");
    assert!(set.group_of(ids[1]).is_none());
}

#[test]
fn an_item_is_in_at_most_one_group_and_moves_with_its_captures() {
    let (mut set, ids) = set_with(2);
    let a = set.new_group(None, GroupMode::default()).unwrap();
    set.add_to_group(a, ids[0]).unwrap();
    set.add_to_group(a, ids[1]).unwrap();
    let cap = CaptureDef::new("csrf", CaptureWhere::Json, "$.csrf");
    set.set_captures(ids[0], vec![cap.clone()]).unwrap();
    let b = set.new_group(None, GroupMode::default()).unwrap();
    assert_eq!(set.add_to_group(b, ids[0]), Ok(Some(a)));
    assert_eq!(members(&set, a), vec![ids[1]]);
    assert_eq!(members(&set, b), vec![ids[0]]);
    assert_eq!(
        set.group(b)
            .and_then(|g| g.member(ids[0]))
            .map(|m| m.captures.clone()),
        Some(vec![cap])
    );
    // Moving the last member out deletes the old group.
    assert_eq!(set.add_to_group(b, ids[1]), Ok(Some(a)));
    assert!(set.group(a).is_none());
}

#[test]
fn closing_a_tab_removes_it_and_an_empty_group_goes() {
    let (mut set, ids) = set_with(2);
    let g = set.new_group(None, GroupMode::default()).unwrap();
    set.add_to_group(g, ids[0]).unwrap();
    set.add_to_group(g, ids[1]).unwrap();
    set.close(ids[0]);
    assert_eq!(members(&set, g), vec![ids[1]]);
    set.close(ids[1]);
    assert!(set.groups().is_empty());
}

#[test]
fn bounds_are_enforced() {
    let (mut set, ids) = set_with(MAX_MEMBERS + 1);
    let g = set.new_group(None, GroupMode::default()).unwrap();
    for id in ids.iter().take(MAX_MEMBERS) {
        set.add_to_group(g, *id).unwrap();
    }
    assert_eq!(set.add_to_group(g, ids[MAX_MEMBERS]), Err(GroupError::Full));
    let mut many = RecastSet::new();
    for _ in 0..MAX_GROUPS {
        many.new_group(None, GroupMode::default()).unwrap();
    }
    assert_eq!(
        many.new_group(None, GroupMode::default()),
        Err(GroupError::TooManyGroups)
    );
    let caps = (0..9)
        .map(|i| CaptureDef::new(format!("c{i}"), CaptureWhere::Header, "X"))
        .collect();
    assert_eq!(
        set.set_captures(ids[0], caps),
        Err(GroupError::TooManyCaptures)
    );
    let bad = vec![CaptureDef::new("c", CaptureWhere::Regex, "(")];
    assert!(matches!(
        set.set_captures(ids[0], bad),
        Err(GroupError::Capture { .. })
    ));
    assert_eq!(
        set.set_captures(ids[MAX_MEMBERS], vec![]),
        Err(GroupError::NotMember)
    );
}

#[test]
fn groups_round_trip_through_serde() {
    let (mut set, ids) = set_with(3);
    let g = set
        .new_group(Some("login flow"), GroupMode::AtOnce)
        .unwrap();
    set.add_to_group(g, ids[2]).unwrap();
    set.add_to_group(g, ids[0]).unwrap();
    set.set_shared_cookies(g, false);
    set.set_captures(
        ids[2],
        vec![CaptureDef::new("csrf", CaptureWhere::Regex, "csrf=(\\w+)")],
    )
    .unwrap();
    let json = serde_json::to_string(&set).unwrap();
    assert!(json.contains("\"mode\":\"at-once\""), "{json}");
    let back: RecastSet = serde_json::from_str(&json).unwrap();
    let bg = back.group(g).unwrap();
    assert_eq!(bg.name(), "login flow");
    assert_eq!(bg.mode(), GroupMode::AtOnce);
    assert!(!bg.shared_cookies());
    assert_eq!(members(&back, g), vec![ids[2], ids[0]]);
    assert_eq!(bg.member(ids[2]).map(|m| m.captures.len()), Some(1));
    // A new group after the load gets a fresh id.
    let mut back = back;
    let h = back.new_group(None, GroupMode::default()).unwrap();
    assert_ne!(h, g);
}

#[test]
fn a_set_without_groups_writes_no_groups_key() {
    let (set, _) = set_with(1);
    let json = serde_json::to_string(&set).unwrap();
    assert!(!json.contains("groups"), "{json}");
}

#[test]
fn hand_edited_groups_are_repaired_on_load() {
    let json = r#"{"tabs":[
        {"id":1,"request":""},{"id":2,"request":""},{"id":2,"request":""}
      ],
      "groups":[
        {"id":0,"name":"","members":[{"tab":1},{"tab":9},{"tab":1}]},
        {"id":7,"name":"b","members":[{"tab":1},{"tab":2,
          "captures":[{"name":"ok","from":"header","expr":"X"},
                      {"name":"bad","from":"regex","expr":"("},
                      {"name":"target.host","from":"header","expr":"X"}]}]},
        {"id":7,"name":"dup","members":[]},
        {"id":8,"name":"x","mode":"sequence-separate-connections","members":[{"tab":2}]}
      ]}"#;
    let set: RecastSet = serde_json::from_str(json).unwrap();
    let groups = set.groups();
    // Group 0 keeps tab 1 once (the missing tab 9 and the repeat went) and
    // gets a fresh id and a name; group 7 loses tab 1 (first group wins);
    // the empty duplicate goes; group 8 loses tab 2 (already in 7) and goes.
    assert_eq!(groups.len(), 2, "{groups:?}");
    assert_ne!(groups[0].id().0, 0);
    assert_eq!(groups[0].name(), "Group 1");
    assert_eq!(
        groups[0]
            .members()
            .iter()
            .map(|m| m.tab)
            .collect::<Vec<_>>(),
        vec![TabId(1)]
    );
    assert_eq!(groups[1].id().0, 7);
    let m = &groups[1].members()[0];
    assert_eq!(m.tab, TabId(2));
    assert_eq!(
        m.captures
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["ok"],
        "invalid captures are dropped, the group kept"
    );
}

#[test]
fn members_follow_renumbered_tabs() {
    // Tab ids near u64::MAX are renumbered from 1; the group follows.
    let big = u64::MAX - 1;
    let json = format!(
        r#"{{"tabs":[{{"id":{big},"request":""}}],"groups":[{{"id":1,"name":"g","members":[{{"tab":{big}}}]}}]}}"#
    );
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    let id = set.tabs()[0].id();
    assert_eq!(id, TabId(1));
    assert_eq!(set.group_of(id).map(|g| g.name()), Some("g"));
}

#[test]
fn the_original_bytes_are_kept_and_persisted() {
    let tab = RecastTab::from_message(req("/a"), t());
    assert_eq!(
        tab.original().map(|m| m.as_bytes().to_vec()),
        Some(req("/a").as_bytes().to_vec())
    );
    assert!(RecastTab::blank().original().is_none());
    let mut set = RecastSet::new();
    let id = set.open(tab);
    set.tab_mut(id).unwrap().set_request(req("/b"));
    let dup = set.duplicate(id).unwrap();
    assert!(set.tab(dup).and_then(RecastTab::original).is_some());
    let json = serde_json::to_string(&set).unwrap();
    let back: RecastSet = serde_json::from_str(&json).unwrap();
    let t = back.tab(id).unwrap();
    assert_eq!(
        t.original().map(|m| m.as_bytes()),
        Some(req("/a").as_bytes())
    );
    assert_eq!(t.draft().as_bytes(), req("/b").as_bytes());
    // A tab saved before Q3 has no original: no marks.
    let old: RecastSet =
        serde_json::from_str(r#"{"tabs":[{"id":1,"request":"R0VUIC8="}]}"#).unwrap();
    assert!(old.tabs()[0].original().is_none());
}

/// The per-member cookie opt-out (the engine's per-step `use_cookie_jar`).
#[test]
fn a_member_can_opt_out_of_the_cookie_jar() {
    let (mut set, ids) = set_with(3);
    let g = set.new_group(None, GroupMode::default()).unwrap();
    set.add_to_group(g, ids[0]).unwrap();
    let member = |set: &RecastSet| {
        set.group(g)
            .and_then(|g| g.member(ids[0]))
            .map(|m| m.use_cookie_jar)
    };
    assert_eq!(member(&set), Some(true), "on by default");
    assert!(set.set_member_cookies(ids[0], false));
    assert_eq!(member(&set), Some(false));
    assert!(!set.set_member_cookies(ids[1], false), "not a member");
}

/// The Recast editor's `{{name}}` highlighting: what each member can read
/// under each mode, the same rule as the cast's own check.
#[test]
fn var_state_reads_what_an_earlier_member_of_a_sequence_captures() {
    use super::group::GroupMember;
    use super::{var_state, VarState};
    let (_set, ids) = set_with(3);
    let mut login = GroupMember::new(ids[0]);
    login.captures = vec![CaptureDef::new("csrf", CaptureWhere::Header, "X-Csrf")];
    let mut item = GroupMember::new(ids[1]);
    item.captures = vec![CaptureDef::new("tok", CaptureWhere::Regex, "t=(\\w+)")];
    let members = vec![login, item, GroupMember::new(ids[2])];
    let seq = GroupMode::SequenceOneConnection;
    assert_eq!(var_state(seq, &members, ids[1], "csrf"), VarState::Captured);
    assert_eq!(var_state(seq, &members, ids[2], "tok"), VarState::Captured);
    // Its own or a later capture is not there yet.
    assert_eq!(
        var_state(seq, &members, ids[1], "tok"),
        VarState::NotEarlier
    );
    assert_eq!(
        var_state(seq, &members, ids[0], "csrf"),
        VarState::NotEarlier
    );
    assert_eq!(var_state(seq, &members, ids[2], "nope"), VarState::Nowhere);
    let sep = GroupMode::SequenceSeparateConnections;
    assert_eq!(var_state(sep, &members, ids[1], "csrf"), VarState::Captured);
    assert_eq!(
        var_state(GroupMode::AtOnce, &members, ids[1], "csrf"),
        VarState::NotAtOnce
    );
    assert_eq!(
        var_state(GroupMode::OneRequest, &members, ids[1], "csrf"),
        VarState::OneRequest
    );
    // Seeded names are always there.
    assert!(var_state(GroupMode::AtOnce, &members, ids[0], "target.host").is_captured());
    // A tab outside the group reads nothing.
    let (_s, other) = set_with(1);
    assert_eq!(
        var_state(seq, &members, other[0], "csrf"),
        VarState::NotEarlier
    );
}
