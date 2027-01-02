//! Editing tags and notes on entities (EG5b, spec `docs/ux/entity-graph.md`
//! P5b): which refs take an edit, what an edit queues, and the typed
//! reasons a dialog shows when one is refused.
//!
//! The rules on the values live with their components
//! ([`Tags::with`]/[`Tags::without`], [`Note::check_text`]); this module
//! resolves a ref to the one world entity an edit lands on and turns the
//! edit into [`Commands`] for the world's one writer (a `set` replaces a
//! [`Tags`] or [`Note`] value; an empty one is removed). The plan reads
//! the world as it is when it runs, so an add or a remove is never lost to
//! an edit made in between. Nothing here reads or writes a secret: a note
//! is the user's own text.
//!
//! Which entities: a host, a service (port), an endpoint (method + path, or
//! a path with one method) and a param. **Not** findings (they have their
//! own tags), credentials (spec P5b: not in this phase), a plugin's entity,
//! a path with several methods or anything the store derives (a request, a
//! value, a JWT, …).

use super::super::shared::KeptWhy;
use super::super::world::components::{Note, NoteError, TagError, Tags};
use super::super::world::{Commands, Component, EntityId, KeyKind, World};
use super::entity_ref::EntityRef;
use super::model::ViewKind;
use super::{label, lookup, Target};

/// One edit of an entity's tags or note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityEdit {
    /// Add this tag (as typed: folded and checked).
    TagAdd(String),
    /// Take this tag off (as stored).
    TagRemove(String),
    /// Replace the note; an empty text removes it.
    NoteSet(String),
}

/// An entity's tags and note, as an edit dialog shows them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditState {
    /// The entity's title (`shop.acme.test`, `GET /login`), raw.
    pub title: String,
    /// What it is.
    pub kind: Option<ViewKind>,
    /// Its tags as stored, sorted (raw: a plugin's may break the grammar).
    pub tags: Vec<String>,
    /// Its whole note (empty when it has none).
    pub note: String,
}

/// Why an edit (or opening an edit dialog) was refused. The text is what a
/// dialog's hint line or a toast says.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditRefused {
    /// Something the store derives (a request, a value, a JWT, …).
    #[error("Can't tag this · a {0} is not an entity")]
    NotAnEntity(&'static str),
    /// An entity of a kind that takes no tags here.
    #[error("Can't tag this · {0}")]
    Kind(&'static str),
    /// The world does not hold it (yet).
    #[error("Can't tag this · {0}")]
    Missing(String),
    /// A path with several methods: one endpoint per method.
    #[error("Can't tag this · pick one of its {0} methods")]
    Several(usize),
    /// The tag was refused.
    #[error("{0}")]
    Tag(#[from] TagError),
    /// The tag to remove is not set.
    #[error("Tag not set")]
    TagNotSet,
    /// The note was refused.
    #[error("{0}")]
    Note(#[from] NoteError),
    /// The saved row this edit would replace is one this build keeps
    /// untouched (5.14, QA-EG5b-1): nothing is changed.
    #[error("Can't edit the {} · {}", .0.noun(), .1.long())]
    Kept(EditPart, KeptWhy),
}

/// Which saved value an edit changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditPart {
    /// The tags.
    Tags,
    /// The note.
    Note,
}

impl EditPart {
    /// The component the part is saved as.
    pub fn component(self) -> &'static str {
        match self {
            Self::Tags => <Tags as Component>::NAME,
            Self::Note => <Note as Component>::NAME,
        }
    }

    /// `tags`, `note`.
    pub fn noun(self) -> &'static str {
        match self {
            Self::Tags => "tags",
            Self::Note => "note",
        }
    }
}

impl EntityEdit {
    /// The part it changes.
    pub fn part(&self) -> EditPart {
        match self {
            Self::TagAdd(_) | Self::TagRemove(_) => EditPart::Tags,
            Self::NoteSet(_) => EditPart::Note,
        }
    }
}

/// Why the `Edit` rows of a menu on an entity are drawn disabled (EG5b
/// review, spec P5b: "disabled with the reason"), read when its card is
/// built. The edit itself still refuses with the whole reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditBlock {
    /// A path with several methods: one endpoint per method.
    SeveralMethods(usize),
    /// The saved overlay cannot be used (a newer format, a failed load).
    Unavailable,
    /// The saved overlay is not read yet.
    Loading,
    /// The saved row of its tags or note (or both) is one this build keeps
    /// untouched (5.14: a newer version, unreadable data): an edit of that
    /// part would not be saved, so it is refused (QA-EG5b-1).
    Kept {
        /// Why the tags cannot be changed, when they cannot.
        tags: Option<KeptWhy>,
        /// Why the note cannot be changed, when it cannot.
        note: Option<KeptWhy>,
    },
}

impl EditBlock {
    /// The short reason a disabled menu row shows (for a [`Self::Kept`]
    /// block, the first kept part's).
    pub fn short(self) -> &'static str {
        match self {
            Self::SeveralMethods(_) => "pick one method",
            Self::Unavailable => "tags unavailable",
            Self::Loading => "tags still loading",
            Self::Kept { tags, note } => tags.or(note).map_or("", KeptWhy::short),
        }
    }

    /// The short reason an edit of `part` is refused, or `None` when this
    /// block leaves that part editable (a [`Self::Kept`] block of the other
    /// part only).
    pub fn blocks(self, part: EditPart) -> Option<&'static str> {
        match (self, part) {
            (Self::Kept { tags, .. }, EditPart::Tags) => tags.map(KeptWhy::short),
            (Self::Kept { note, .. }, EditPart::Note) => note.map(KeptWhy::short),
            (Self::Unavailable, EditPart::Note) => Some("note unavailable"),
            (Self::Loading, EditPart::Note) => Some("note still loading"),
            (block, _) => Some(block.short()),
        }
    }

    /// The block of an edit of `target` while the overlay is `overlay`.
    pub(super) fn of(
        world: &World,
        target: &Target,
        overlay: &super::super::OverlayCover,
    ) -> Option<Self> {
        use super::super::OverlayCover;
        if let Target::Path { endpoints, .. } = target {
            if endpoints.len() > 1 {
                return Some(Self::SeveralMethods(endpoints.len()));
            }
        }
        let load = match overlay {
            OverlayCover::Loaded(load) => load,
            OverlayCover::Unavailable(_) => return Some(Self::Unavailable),
            OverlayCover::NotLoaded => return Some(Self::Loading),
        };
        let id = match target {
            Target::One(id, _) => *id,
            Target::Path { endpoints, .. } => *endpoints.first()?,
            _ => return None,
        };
        let tags = kept_why(world, load, id, EditPart::Tags);
        let note = kept_why(world, load, id, EditPart::Note);
        (tags.is_some() || note.is_some()).then_some(Self::Kept { tags, note })
    }
}

/// Why the saved row an edit of `part` on `id` would replace is kept
/// untouched, when it is: the row under the entity's primary key, where
/// the overlay writes (the tracker's own test before it skips a write).
fn kept_why(
    world: &World,
    load: &super::super::OverlayLoad,
    id: EntityId,
    part: EditPart,
) -> Option<KeptWhy> {
    if load.kept_rows.is_empty() {
        return None;
    }
    let key = world.durable_key(id)?.to_string();
    load.kept_rows
        .get(&(key, part.component().to_owned()))
        .copied()
}

/// Refuses an edit of `part` on `id` when the overlay would skip its write.
fn refuse_kept(
    world: &World,
    overlay: &super::super::OverlayCover,
    id: EntityId,
    part: EditPart,
) -> Result<(), EditRefused> {
    if let super::super::OverlayCover::Loaded(load) = overlay {
        if let Some(why) = kept_why(world, load, id, part) {
            return Err(EditRefused::Kept(part, why));
        }
    }
    Ok(())
}

/// True for the kinds of card that take tags and a note.
pub fn editable_kind(kind: ViewKind) -> bool {
    matches!(
        kind,
        ViewKind::Host | ViewKind::Port | ViewKind::Endpoint | ViewKind::Param
    )
}

/// A cheap look at a ref, without the world: false when it can never take
/// a tag (a store-derived node, a finding, a credential, a plugin's
/// entity, a project-wide param name). True does not promise the world
/// holds it; the edit itself says why when it does not.
pub fn ref_may_edit(r: &EntityRef) -> bool {
    use super::super::node::NodeId;
    match r {
        EntityRef::Entity(key) => matches!(
            key.kind(),
            KeyKind::Host | KeyKind::Port | KeyKind::Endpoint | KeyKind::Param
        ),
        EntityRef::Node(n) => matches!(
            n,
            NodeId::Host(_) | NodeId::Service { .. } | NodeId::Endpoint { .. }
        ),
    }
}

/// The one entity an edit of `r` lands on, or why there is none.
fn edit_target(world: &World, r: &EntityRef) -> Result<EntityId, EditRefused> {
    match lookup(world, r) {
        Target::One(id, kind) => match kind {
            KeyKind::Host | KeyKind::Port | KeyKind::Endpoint | KeyKind::Param => Ok(id),
            KeyKind::Finding => Err(EditRefused::Kind("a finding has its own tags")),
            KeyKind::Credential => Err(EditRefused::Kind("credentials take no tags yet")),
            KeyKind::Plugin => Err(EditRefused::Kind("a plugin's entity")),
        },
        Target::Path { endpoints, .. } => match endpoints.as_slice() {
            [one] => Ok(*one),
            [] => Err(EditRefused::Missing("not in the graph yet".to_owned())),
            many => Err(EditRefused::Several(many.len())),
        },
        Target::Name(_) => Err(EditRefused::Kind("pick the param of one endpoint")),
        Target::Missing(why) => Err(EditRefused::Missing(why)),
        Target::Store => Err(EditRefused::NotAnEntity(r.kind_word())),
    }
}

/// The entity's tags and note as they are now.
fn state_of(world: &World, r: &EntityRef, id: EntityId) -> EditState {
    let target = lookup(world, r);
    let (kind, node, _) = label(world, r, &target);
    // A one-method path names its endpoint (the card's title does too).
    let title = match (&target, node) {
        (Target::Path { .. }, _) => super::endpoint_label(world, id).unwrap_or_default(),
        (_, Some(n)) => n.label,
        (_, None) => String::new(),
    };
    let kind = match target {
        Target::Path { .. } => ViewKind::Endpoint,
        _ => kind,
    };
    EditState {
        title,
        kind: Some(kind),
        tags: world
            .get::<Tags>(id)
            .map(|t| t.tags.iter().cloned().collect())
            .unwrap_or_default(),
        note: world
            .get::<Note>(id)
            .map(|n| n.text.clone())
            .unwrap_or_default(),
    }
}

/// What an edit dialog opens on: `r`'s tags and whole note, or why `r`
/// takes none.
pub fn edit_state(world: &World, r: &EntityRef) -> Result<EditState, EditRefused> {
    let id = edit_target(world, r)?;
    Ok(state_of(world, r, id))
}

/// [`edit_state`] for a dialog that edits `part`: refused when the saved
/// row of that part is kept untouched (QA-EG5b-1: a dialog never opens on
/// a value it could not save).
pub fn edit_state_for(
    world: &World,
    overlay: &super::super::OverlayCover,
    r: &EntityRef,
    part: EditPart,
) -> Result<EditState, EditRefused> {
    let id = edit_target(world, r)?;
    refuse_kept(world, overlay, id, part)?;
    Ok(state_of(world, r, id))
}

/// Plans `edit` of `r` against the world as it is: the commands that make
/// it (empty when it changes nothing, a note saved unchanged) and the state
/// after them, or why it is refused (nothing is queued then). `overlay` is
/// the world's overlay coverage: an edit whose saved row is kept untouched
/// (5.14) is refused before anything changes, since the overlay would skip
/// its write and the world would hold a value that is never saved
/// (QA-EG5b-1).
pub fn plan_edit(
    world: &World,
    overlay: &super::super::OverlayCover,
    r: &EntityRef,
    edit: &EntityEdit,
) -> Result<(Commands, EditState), EditRefused> {
    let id = edit_target(world, r)?;
    refuse_kept(world, overlay, id, edit.part())?;
    let mut state = state_of(world, r, id);
    let mut c = Commands::new();
    let tags = world.get::<Tags>(id).cloned().unwrap_or_default();
    match edit {
        EntityEdit::TagAdd(raw) => {
            let next = tags.with(raw)?;
            state.tags = next.tags.iter().cloned().collect();
            c.set(id, next);
        }
        EntityEdit::TagRemove(tag) => {
            let next = tags.without(tag).ok_or(EditRefused::TagNotSet)?;
            state.tags = next.tags.iter().cloned().collect();
            if next.tags.is_empty() {
                c.remove::<Tags>(id);
            } else {
                c.set(id, next);
            }
        }
        EntityEdit::NoteSet(text) => {
            Note::check_text(text)?;
            if *text != state.note {
                if text.is_empty() {
                    c.remove::<Note>(id);
                } else {
                    c.set(id, Note::new(text));
                }
            }
            state.note = text.clone();
        }
    }
    Ok((c, state))
}

/// Every tag set on the Map, sorted, for the project's list of names.
pub fn tag_names(world: &World) -> Vec<String> {
    let all: std::collections::BTreeSet<&String> =
        world.iter::<Tags>().flat_map(|(_, t)| &t.tags).collect();
    all.into_iter().cloned().collect()
}

/// How many entities carry `tag` (as stored).
pub fn tagged_entities(world: &World, tag: &str) -> usize {
    world
        .iter::<Tags>()
        .filter(|(_, t)| t.tags.contains(tag))
        .count()
}

/// Plans renaming `from` (as stored) to `to` (as typed), or with `None`
/// deleting it, on every entity that carries it: the commands and how many
/// entities they change. An entity whose saved tags this build keeps
/// untouched is left alone, as a single edit of it is refused.
pub fn plan_retag(
    world: &World,
    overlay: &super::super::OverlayCover,
    from: &str,
    to: Option<&str>,
) -> Result<(Commands, usize), TagError> {
    let to = to.map(Tags::normalise_tag).transpose()?;
    let mut c = Commands::new();
    let mut changed = 0;
    if to.as_deref() == Some(from) {
        return Ok((c, changed));
    }
    for (id, tags) in world.iter::<Tags>() {
        if refuse_kept(world, overlay, id, EditPart::Tags).is_err() {
            continue;
        }
        let Some(mut next) = tags.without(from) else {
            continue;
        };
        next.tags.extend(to.clone());
        changed += 1;
        if next.tags.is_empty() {
            c.remove::<Tags>(id);
        } else {
            c.set(id, next);
        }
    }
    Ok((c, changed))
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
