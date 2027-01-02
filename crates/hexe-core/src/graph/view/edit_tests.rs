//! Tags and notes edits (EG5b): which refs take one, the validation table,
//! folding, the caps, and an entity merge keeping both sides.

use std::num::NonZeroU16;

use super::*;
use crate::assets::Proto;
use crate::findings::FindingId;
use crate::graph::node::NodeId;
use crate::graph::world::components::{Endpoint, MAX_NOTE_BYTES, MAX_TAGS};
use crate::graph::world::{
    DurableKey, EndpointPath, EntityKey, HostKey, Method, ParamLocation, ParamName,
};
use crate::history::HistoryId;

/// A world with `shop.example:443`, `GET /login` and `POST /login`, the
/// query param `next` on `GET /login`, and one finding.
fn world() -> (World, EntityId, EntityId) {
    let finding = FindingId::from_bytes([7; 16]);
    let mut w = World::new();
    let mut c = Commands::new();
    let host = c.host(HostKey::parse("shop.example").unwrap());
    let port = c.port(host, Proto::Tcp, NonZeroU16::new(443).unwrap());
    for m in ["GET", "POST"] {
        let path = EndpointPath::new(b"/login").unwrap();
        let e = c.endpoint(port, Method::new(m.as_bytes()), path.clone());
        c.set(
            e,
            Endpoint {
                method: Method::new(m.as_bytes()),
                path,
            },
        );
        if m == "GET" {
            c.param(
                e,
                ParamLocation::Query,
                ParamName::new(ParamLocation::Query, b"next").unwrap(),
            );
        }
    }
    c.upsert(EntityKey::Finding(finding));
    w.apply(c);
    let h = w
        .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
        .unwrap();
    let p = w
        .lookup(&EntityKey::Port {
            host: h,
            proto: Proto::Tcp,
            number: NonZeroU16::new(443).unwrap(),
        })
        .unwrap();
    (w, h, p)
}

fn host_ref() -> EntityRef {
    EntityRef::Entity(DurableKey::host(HostKey::parse("shop.example").unwrap()))
}

fn endpoint_ref(m: &str) -> EntityRef {
    EntityRef::Entity(
        DurableKey::host(HostKey::parse("shop.example").unwrap())
            .port(Proto::Tcp, 443)
            .unwrap()
            .endpoint(
                Method::new(m.as_bytes()),
                EndpointPath::new(b"/login").unwrap(),
            )
            .unwrap(),
    )
}

/// An overlay that was read and keeps no row untouched.
static LOADED: std::sync::LazyLock<crate::graph::OverlayCover> =
    std::sync::LazyLock::new(|| crate::graph::OverlayCover::Loaded(Default::default()));

/// Plans and applies `edit`; the state it answered.
fn edit(w: &mut World, r: &EntityRef, e: EntityEdit) -> Result<EditState, EditRefused> {
    let (c, state) = plan_edit(w, &LOADED, r, &e)?;
    w.apply(c);
    Ok(state)
}

#[test]
fn the_validation_table_refuses_with_the_spec_words() {
    let (mut w, _, _) = world();
    let r = host_ref();
    let table: &[(&str, Result<(), &str>)] = &[
        ("prod", Ok(())),
        ("Login-Flow", Ok(())),
        ("reviewed.v2:x_y", Ok(())),
        // TAGS: the grammar is the exchanges' too, free text on one line.
        ("PDF  generator", Ok(())),
        (
            "a,b",
            Err("A tag holds no comma, control or invisible character"),
        ),
        ("", Err("A tag is 1 to 64 characters")),
        (&"a".repeat(65), Err("A tag is 1 to 64 characters")),
        ("PROD", Err("Tag already set")),
        ("ünï", Ok(())),
        (
            "a\u{202e}b",
            Err("A tag holds no comma, control or invisible character"),
        ),
    ];
    for (raw, want) in table {
        let got = edit(&mut w, &r, EntityEdit::TagAdd((*raw).to_owned()));
        match want {
            Ok(()) => assert!(got.is_ok(), "{raw:?}: {got:?}"),
            Err(words) => assert_eq!(
                got.map(|_| ()).map_err(|e| e.to_string()),
                Err((*words).to_owned()),
                "{raw:?}"
            ),
        }
    }
    // Folded on the way in: `Login-Flow` is stored `login-flow`.
    let s = edit_state(&w, &r).unwrap();
    assert_eq!(
        s.tags,
        [
            "login-flow",
            "pdf generator",
            "prod",
            "reviewed.v2:x_y",
            "ünï"
        ]
    );
    assert_eq!(s.title, "shop.example");
    assert_eq!(s.kind, Some(ViewKind::Host));
}

/// TAGS: a rename or a delete reaches every entity that carries the tag,
/// and two that meet under one name become one.
#[test]
fn retagging_reaches_every_entity_at_once() {
    let (mut w, _, _) = world();
    for r in [host_ref(), endpoint_ref("GET")] {
        edit(&mut w, &r, EntityEdit::TagAdd("pfd".into())).unwrap();
    }
    edit(&mut w, &host_ref(), EntityEdit::TagAdd("pdf".into())).unwrap();
    assert_eq!(tag_names(&w), ["pdf", "pfd"]);
    assert_eq!(tagged_entities(&w, "pfd"), 2);
    let (c, n) = plan_retag(&w, &LOADED, "pfd", Some(" PDF ")).unwrap();
    assert_eq!(n, 2);
    w.apply(c);
    assert_eq!(tag_names(&w), ["pdf"]);
    assert_eq!(tagged_entities(&w, "pdf"), 2);
    assert!(plan_retag(&w, &LOADED, "pdf", Some("a,b")).is_err());
    let (c, n) = plan_retag(&w, &LOADED, "pdf", None).unwrap();
    assert_eq!(n, 2);
    w.apply(c);
    assert!(tag_names(&w).is_empty());
    assert_eq!(plan_retag(&w, &LOADED, "pdf", None).unwrap().1, 0);
}

#[test]
fn the_257th_tag_is_refused_and_nothing_is_queued() {
    let (mut w, h, _) = world();
    let r = host_ref();
    let mut c = Commands::new();
    let mut full = Tags::default();
    for i in 0..MAX_TAGS {
        full = full.with(&format!("t{i}")).unwrap();
    }
    c.set(h, full);
    w.apply(c);
    let refused = plan_edit(&w, &LOADED, &r, &EntityEdit::TagAdd("one-more".into()));
    assert_eq!(
        refused.map(|_| ()).map_err(|e| e.to_string()),
        Err("256 tags is the limit".to_owned())
    );
    assert_eq!(w.get::<Tags>(h).unwrap().tags.len(), MAX_TAGS);
}

#[test]
fn remove_takes_one_tag_off_and_the_last_removes_the_component() {
    let (mut w, h, _) = world();
    let r = host_ref();
    edit(&mut w, &r, EntityEdit::TagAdd("prod".into())).unwrap();
    edit(&mut w, &r, EntityEdit::TagAdd("keep".into())).unwrap();
    let s = edit(&mut w, &r, EntityEdit::TagRemove("prod".into())).unwrap();
    assert_eq!(s.tags, ["keep"]);
    assert_eq!(
        plan_edit(&w, &LOADED, &r, &EntityEdit::TagRemove("prod".into())).map(|_| ()),
        Err(EditRefused::TagNotSet)
    );
    edit(&mut w, &r, EntityEdit::TagRemove("keep".into())).unwrap();
    assert!(w.get::<Tags>(h).is_none());
    // A plugin's tag that breaks the grammar can still be taken off.
    let mut c = Commands::new();
    c.set(
        h,
        Tags {
            tags: ["Bad Tag".to_owned()].into_iter().collect(),
        },
    );
    w.apply(c);
    edit(&mut w, &r, EntityEdit::TagRemove("Bad Tag".into())).unwrap();
    assert!(w.get::<Tags>(h).is_none());
}

#[test]
fn a_note_is_set_replaced_cleared_and_refused_over_the_cap() {
    let (mut w, _, p) = world();
    let r = EntityRef::from_node(NodeId::Service {
        host: "shop.example".into(),
        port: 443,
    });
    let s = edit(
        &mut w,
        &r,
        EntityEdit::NoteSet("Ask Sam first.\nRate limit 5/min".into()),
    )
    .unwrap();
    assert_eq!(s.note, "Ask Sam first.\nRate limit 5/min");
    assert_eq!(s.title, "shop.example:443");
    edit(&mut w, &r, EntityEdit::NoteSet("Replaced".into())).unwrap();
    assert_eq!(w.get::<Note>(p).unwrap().text, "Replaced");
    // Saved unchanged: nothing queued.
    let (c, _) = plan_edit(&w, &LOADED, &r, &EntityEdit::NoteSet("Replaced".into())).unwrap();
    assert!(c.is_empty());
    let over = "n".repeat(MAX_NOTE_BYTES + 812);
    assert_eq!(
        plan_edit(&w, &LOADED, &r, &EntityEdit::NoteSet(over))
            .map(|_| ())
            .map_err(|e| e.to_string()),
        Err("812 bytes over the limit".to_owned())
    );
    let at_cap = "n".repeat(MAX_NOTE_BYTES);
    assert!(plan_edit(&w, &LOADED, &r, &EntityEdit::NoteSet(at_cap)).is_ok());
    edit(&mut w, &r, EntityEdit::NoteSet(String::new())).unwrap();
    assert!(w.get::<Note>(p).is_none());
}

#[test]
fn endpoints_and_params_take_tags_paths_with_several_methods_do_not() {
    let (mut w, _, _) = world();
    let get = endpoint_ref("GET");
    let s = edit(&mut w, &get, EntityEdit::TagAdd("login".into())).unwrap();
    assert_eq!(s.title, "GET /login");
    assert_eq!(s.kind, Some(ViewKind::Endpoint));
    // The path has GET and POST: pick one.
    let path = EntityRef::Node(NodeId::Endpoint {
        origin: "https://shop.example".into(),
        path: "/login".into(),
    });
    assert_eq!(
        plan_edit(&w, &LOADED, &path, &EntityEdit::TagAdd("x".into())).map(|_| ()),
        Err(EditRefused::Several(2))
    );
    let param = EntityRef::Entity(
        DurableKey::host(HostKey::parse("shop.example").unwrap())
            .port(Proto::Tcp, 443)
            .unwrap()
            .endpoint(Method::new(b"GET"), EndpointPath::new(b"/login").unwrap())
            .unwrap()
            .param(
                ParamLocation::Query,
                ParamName::new(ParamLocation::Query, b"next").unwrap(),
            )
            .unwrap(),
    );
    assert!(ref_may_edit(&param));
    let s = edit(&mut w, &param, EntityEdit::TagAdd("redirect".into())).unwrap();
    assert_eq!(s.tags, ["redirect"]);
    assert_eq!(s.kind, Some(ViewKind::Param));
}

#[test]
fn virtual_nodes_findings_and_missing_hosts_are_refused_with_a_reason() {
    let (w, _, _) = world();
    let request = EntityRef::Node(NodeId::Request(HistoryId(7)));
    assert!(!ref_may_edit(&request));
    let e = plan_edit(&w, &LOADED, &request, &EntityEdit::TagAdd("x".into())).map(|_| ());
    assert_eq!(e, Err(EditRefused::NotAnEntity("request")));
    assert_eq!(
        e.map_err(|e| e.to_string()),
        Err("Can't tag this · a request is not an entity".to_owned())
    );
    let jwt = EntityRef::Node(NodeId::Jwt("eyJ".into()));
    assert!(plan_edit(&w, &LOADED, &jwt, &EntityEdit::NoteSet("x".into())).is_err());
    let f = EntityRef::from_node(NodeId::Finding(FindingId::from_bytes([7; 16])));
    assert!(!ref_may_edit(&f));
    assert!(matches!(
        plan_edit(&w, &LOADED, &f, &EntityEdit::TagAdd("x".into())),
        Err(EditRefused::Kind(_))
    ));
    let gone = EntityRef::Entity(DurableKey::host(HostKey::parse("gone.example").unwrap()));
    assert!(matches!(
        edit_state(&w, &gone),
        Err(EditRefused::Missing(_))
    ));
}

#[test]
fn a_merge_keeps_both_entities_tags_and_joins_their_notes() {
    let mut w = World::new();
    let mut c = Commands::new();
    c.host(HostKey::parse("shop.example").unwrap());
    c.host(HostKey::parse("192.0.2.10").unwrap());
    w.apply(c);
    let a = EntityRef::Entity(DurableKey::host(HostKey::parse("shop.example").unwrap()));
    let b = EntityRef::Entity(DurableKey::host(HostKey::parse("192.0.2.10").unwrap()));
    edit(&mut w, &a, EntityEdit::TagAdd("prod".into())).unwrap();
    edit(&mut w, &a, EntityEdit::NoteSet("Staging copy.".into())).unwrap();
    edit(&mut w, &b, EntityEdit::TagAdd("Reviewed".into())).unwrap();
    edit(&mut w, &b, EntityEdit::NoteSet("Ask Sam.".into())).unwrap();
    let ia = w
        .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
        .unwrap();
    let ib = w
        .lookup(&EntityKey::Host(HostKey::parse("192.0.2.10").unwrap()))
        .unwrap();
    let mut c = Commands::new();
    c.merge(ib, ia);
    w.apply(c);
    let s = edit_state(&w, &a).unwrap();
    assert_eq!(s.tags, ["prod", "reviewed"]);
    assert!(
        s.note.contains("Staging copy.") && s.note.contains("Ask Sam."),
        "{s:?}"
    );
    // The merged-away spelling now names the survivor.
    assert_eq!(edit_state(&w, &b).unwrap().tags, ["prod", "reviewed"]);
}

/// QA-EG5b-1: an edit whose saved row the overlay keeps untouched (a newer
/// version, unreadable data) is refused before anything is queued, with
/// the reason; the other part stays editable; the card's block names the
/// kept part only.
#[test]
fn an_edit_of_a_kept_row_is_refused_with_the_reason() {
    use crate::graph::{KeptWhy, OverlayCover, OverlayLoad};
    let (mut w, h, _) = world();
    let key = w.durable_key(h).unwrap().to_string();
    let mut kept = crate::graph::KeptRows::new();
    kept.insert((key.clone(), "tags".to_owned()), KeptWhy::Newer);
    let cover = OverlayCover::Loaded(OverlayLoad {
        kept_rows: std::sync::Arc::new(kept),
        ..OverlayLoad::default()
    });
    let r = host_ref();
    let before = w.version();
    let refused = plan_edit(&w, &cover, &r, &EntityEdit::TagAdd("prod".into()));
    assert_eq!(
        refused.as_ref().map(|_| ()),
        Err(&EditRefused::Kept(EditPart::Tags, KeptWhy::Newer))
    );
    assert_eq!(
        refused.err().map(|e| e.to_string()).as_deref(),
        Some("Can't edit the tags · saved by a newer HEXE · not changed")
    );
    assert!(plan_edit(&w, &cover, &r, &EntityEdit::TagRemove("prod".into())).is_err());
    assert_eq!(
        edit_state_for(&w, &cover, &r, EditPart::Tags).map(|_| ()),
        Err(EditRefused::Kept(EditPart::Tags, KeptWhy::Newer))
    );
    assert!(edit_state_for(&w, &cover, &r, EditPart::Note).is_ok());
    // The note is not kept: it is edited as ever.
    let (c, _) = plan_edit(&w, &cover, &r, &EntityEdit::NoteSet("mine".into())).unwrap();
    w.apply(c);
    assert_eq!(w.get::<Tags>(h), None, "nothing tagged");
    assert!(w.version() > before);
    let target = super::super::lookup(&w, &r);
    let block = EditBlock::of(&w, &target, &cover);
    assert_eq!(
        block,
        Some(EditBlock::Kept {
            tags: Some(KeptWhy::Newer),
            note: None
        })
    );
    let block = block.unwrap();
    assert_eq!(block.blocks(EditPart::Tags), Some("saved by a newer HEXE"));
    assert_eq!(block.blocks(EditPart::Note), None);
    assert_eq!(
        EditBlock::Unavailable.blocks(EditPart::Note),
        Some("note unavailable")
    );
    // Unreadable data says so.
    let mut kept = crate::graph::KeptRows::new();
    kept.insert((key, "note".to_owned()), KeptWhy::Unreadable);
    let cover = OverlayCover::Loaded(OverlayLoad {
        kept_rows: std::sync::Arc::new(kept),
        ..OverlayLoad::default()
    });
    assert_eq!(
        plan_edit(&w, &cover, &r, &EntityEdit::NoteSet("x".into()))
            .err()
            .map(|e| e.to_string())
            .as_deref(),
        Some("Can't edit the note · saved data unreadable · not changed")
    );
}
