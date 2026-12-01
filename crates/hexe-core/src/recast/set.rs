//! The ordered set of Recast tabs.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::engine::RecastEvent;
use super::group::{
    self, CaptureDef, GroupError, GroupId, GroupMember, GroupMode, GroupRepr, RecastGroup,
    MAX_CAPTURES, MAX_GROUPS, MAX_MEMBERS,
};
use super::tab::{RecastTab, TabId};
use crate::http::HttpMessage;
use crate::net::Target;

/// Result of stepping to the next/previous tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabNav {
    /// The active tab changed to this one.
    Moved(TabId),
    /// Already on the last tab; nothing changed. `wrap_to` is the first tab,
    /// for callers that want to wrap instead of falling through to the next
    /// tool.
    PastEnd {
        /// The first tab.
        wrap_to: TabId,
    },
    /// Already on the first tab; nothing changed. `wrap_to` is the last tab.
    PastStart {
        /// The last tab.
        wrap_to: TabId,
    },
    /// There are no tabs.
    Empty,
}

/// All Recast tabs, in display order, with one active tab.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "SetRepr", into = "SetRepr")]
pub struct RecastSet {
    tabs: Vec<RecastTab>,
    active: Option<usize>,
    next_id: u64,
    /// Groups (Q3), in creation order; a tab is in at most one.
    groups: Vec<RecastGroup>,
    next_group: u64,
}

impl RecastSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of tabs.
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// True if there are no tabs.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Tabs in display order.
    pub fn tabs(&self) -> &[RecastTab] {
        &self.tabs
    }

    /// Every tab, mutably (`recast.json`'s compaction, QA-2324).
    pub(crate) fn tabs_mut(&mut self) -> &mut [RecastTab] {
        &mut self.tabs
    }

    /// The tab with this id.
    pub fn tab(&self, id: TabId) -> Option<&RecastTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// The tab with this id, mutably.
    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut RecastTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Display index of a tab.
    pub fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// The active tab's id.
    pub fn active_id(&self) -> Option<TabId> {
        self.active.and_then(|i| self.tabs.get(i)).map(|t| t.id)
    }

    /// The active tab's display index.
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// The active tab.
    pub fn active(&self) -> Option<&RecastTab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    /// The active tab, mutably.
    pub fn active_mut(&mut self) -> Option<&mut RecastTab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    /// Makes `id` the active tab. Returns false if there is no such tab.
    pub fn activate(&mut self, id: TabId) -> bool {
        match self.position(id) {
            Some(i) => {
                self.active = Some(i);
                true
            }
            None => false,
        }
    }

    /// Appends `tab` with a fresh id and activates it.
    pub fn open(&mut self, mut tab: RecastTab) -> TabId {
        let id = self.alloc_id();
        tab.id = id;
        self.tabs.push(tab);
        self.active = Some(self.tabs.len() - 1);
        id
    }

    /// Send to Recast: opens a tab preloaded with `request` for `target`
    /// and activates it. Never sends (rule 9).
    pub fn open_message(&mut self, request: HttpMessage, target: Target) -> TabId {
        self.open(RecastTab::from_message(request, target))
    }

    /// Opens an empty tab with no target.
    pub fn open_blank(&mut self) -> TabId {
        self.open(RecastTab::blank())
    }

    /// Closes a tab, cancelling any send in flight. The active tab stays the
    /// same if it was another one; otherwise its right neighbour (or the new
    /// last tab) becomes active.
    pub fn close(&mut self, id: TabId) -> Option<RecastTab> {
        let i = self.position(id)?;
        let tab = self.tabs.remove(i);
        tab.cancel_send();
        // Closing a tab removes it from its group (an empty group goes);
        // reopening does not put it back (the group may have changed).
        self.remove_from_group(id);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > i => Some(a - 1),
            Some(a) if a == i => Some(i.min(self.tabs.len() - 1)),
            other => other,
        };
        Some(tab)
    }

    /// Renames a tab (`None` or blank restores the automatic title).
    pub fn rename(&mut self, id: TabId, title: Option<String>) -> bool {
        match self.tab_mut(id) {
            Some(t) => {
                t.rename(title);
                true
            }
            None => false,
        }
    }

    /// The Apprentice's namer names tab `id` (AP6 §17), re-checking at
    /// apply time that the operator has not named it since.
    pub fn rename_by_apprentice(
        &mut self,
        id: TabId,
        title: &str,
        fingerprint: u64,
    ) -> Result<(), super::tab::NameRefused> {
        match self.tab_mut(id) {
            Some(t) => t.rename_by_apprentice(title, fingerprint),
            None => Err(super::tab::NameRefused::NoTab),
        }
    }

    /// Restores the automatic title of a tab the Apprentice named.
    pub fn restore_title(&mut self, id: TabId) -> bool {
        self.tab_mut(id).is_some_and(RecastTab::restore_title)
    }

    /// Moves a tab to display index `to` (clamped). The active tab is kept.
    pub fn move_to(&mut self, id: TabId, to: usize) -> bool {
        let Some(from) = self.position(id) else {
            return false;
        };
        let active = self.active_id();
        let tab = self.tabs.remove(from);
        let to = to.min(self.tabs.len());
        self.tabs.insert(to, tab);
        self.active = active.and_then(|a| self.position(a));
        true
    }

    /// Moves a tab `delta` places left (negative) or right (clamped).
    pub fn move_by(&mut self, id: TabId, delta: isize) -> bool {
        let Some(from) = self.position(id) else {
            return false;
        };
        let to = from.saturating_add_signed(delta);
        self.move_to(id, to)
    }

    /// Duplicates a tab (shown request and response, target, options and
    /// title; not history) right after it and activates the copy.
    pub fn duplicate(&mut self, id: TabId) -> Option<TabId> {
        let i = self.position(id)?;
        let mut copy = self.tabs.get(i)?.duplicate();
        let new_id = self.alloc_id();
        copy.id = new_id;
        self.tabs.insert(i + 1, copy);
        self.active = Some(i + 1);
        Some(new_id)
    }

    /// Activates the next tab, or reports [`TabNav::PastEnd`] on the last.
    pub fn next_tab(&mut self) -> TabNav {
        let Some(first) = self.tabs.first() else {
            return TabNav::Empty;
        };
        let first = first.id;
        match self.active {
            Some(a) if a + 1 >= self.tabs.len() => TabNav::PastEnd { wrap_to: first },
            Some(a) => self.step_to(a + 1),
            None => self.step_to(0),
        }
    }

    /// Activates the previous tab, or reports [`TabNav::PastStart`] on the
    /// first.
    pub fn prev_tab(&mut self) -> TabNav {
        let Some(last) = self.tabs.last() else {
            return TabNav::Empty;
        };
        let last_i = self.tabs.len() - 1;
        let last = last.id;
        match self.active {
            Some(0) => TabNav::PastStart { wrap_to: last },
            Some(a) => self.step_to(a - 1),
            None => self.step_to(last_i),
        }
    }

    fn step_to(&mut self, i: usize) -> TabNav {
        match self.tabs.get(i) {
            Some(t) => {
                let id = t.id;
                self.active = Some(i);
                TabNav::Moved(id)
            }
            None => TabNav::Empty,
        }
    }

    /// Applies an engine event to its tab: `Completed`/`Failed` append the
    /// history item, `Cancelled` clears the in-flight mark. Returns false if
    /// the tab is gone or the event is stale.
    pub fn apply(&mut self, event: &RecastEvent) -> bool {
        match event {
            RecastEvent::Started { .. } => false,
            RecastEvent::Completed {
                tab, send, item, ..
            }
            | RecastEvent::Failed {
                tab, send, item, ..
            } => self
                .tab_mut(*tab)
                .is_some_and(|t| t.finish_send(*send, Some(item.as_ref().clone()))),
            RecastEvent::Cancelled { tab, send }
            | RecastEvent::NotSent { tab, send, .. }
            | RecastEvent::RedirectHeld { tab, send, .. } => self
                .tab_mut(*tab)
                .is_some_and(|t| t.finish_send(*send, None)),
        }
    }

    // ---- groups (Q3) ------------------------------------------------------

    /// The groups, in creation order.
    pub fn groups(&self) -> &[RecastGroup] {
        &self.groups
    }

    /// The group with this id.
    pub fn group(&self, id: GroupId) -> Option<&RecastGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    fn group_mut(&mut self, id: GroupId) -> Option<&mut RecastGroup> {
        self.groups.iter_mut().find(|g| g.id == id)
    }

    /// The group `tab` is a member of, if any (at most one).
    pub fn group_of(&self, tab: TabId) -> Option<&RecastGroup> {
        self.groups.iter().find(|g| g.member(tab).is_some())
    }

    /// Makes an empty group (`Group N` when `name` is `None` or blank) with
    /// `mode`. Nothing is sent.
    pub fn new_group(
        &mut self,
        name: Option<&str>,
        mode: GroupMode,
    ) -> Result<GroupId, GroupError> {
        if self.groups.len() >= MAX_GROUPS {
            return Err(GroupError::TooManyGroups);
        }
        self.next_group = self.next_group.max(1);
        let id = GroupId(self.next_group);
        self.next_group = self.next_group.saturating_add(1);
        let name = name
            .and_then(group::clean_name)
            .unwrap_or_else(|| self.free_group_name());
        self.groups.push(RecastGroup {
            id,
            name,
            mode,
            members: Vec::new(),
            shared_cookies: true,
        });
        Ok(id)
    }

    /// The first `Group N` no group is called.
    fn free_group_name(&self) -> String {
        (1..)
            .map(group::default_name)
            .find(|n| self.groups.iter().all(|g| &g.name != n))
            .unwrap_or_else(|| group::default_name(self.groups.len() + 1))
    }

    /// Adds `tab` as the last member of `group`. A tab in another group
    /// moves (its captures go with it); returns the group it left. Nothing
    /// is sent (rule 9). A move into a full group changes nothing.
    pub fn add_to_group(
        &mut self,
        group: GroupId,
        tab: TabId,
    ) -> Result<Option<GroupId>, GroupError> {
        if self.tab(tab).is_none() {
            return Err(GroupError::NoSuchTab);
        }
        let target = self.group(group).ok_or(GroupError::NoSuchGroup)?;
        if target.member(tab).is_some() {
            return Ok(None);
        }
        if target.members.len() >= MAX_MEMBERS {
            return Err(GroupError::Full);
        }
        let mut member = GroupMember::new(tab);
        let mut left = None;
        if let Some(old) = self.groups.iter_mut().find(|g| g.member(tab).is_some()) {
            left = Some(old.id);
            if let Some(i) = old.position(tab) {
                member = old.members.remove(i);
            }
        }
        if let Some(g) = self.group_mut(group) {
            g.members.push(member);
        }
        self.drop_empty_groups(Some(group));
        Ok(left)
    }

    /// Takes `tab` out of its group (the tab stays open); a group left with
    /// no member is deleted. Returns the group it left.
    pub fn remove_from_group(&mut self, tab: TabId) -> Option<GroupId> {
        let g = self.groups.iter_mut().find(|g| g.member(tab).is_some())?;
        let id = g.id;
        g.members.retain(|m| m.tab != tab);
        self.drop_empty_groups(None);
        Some(id)
    }

    /// Moves `tab` `delta` places within its group (clamped). False when
    /// it is in no group or did not move.
    pub fn move_member(&mut self, tab: TabId, delta: isize) -> bool {
        let Some(g) = self.groups.iter_mut().find(|g| g.member(tab).is_some()) else {
            return false;
        };
        let Some(from) = g.position(tab) else {
            return false;
        };
        let to = from
            .saturating_add_signed(delta)
            .min(g.members.len().saturating_sub(1));
        if to == from {
            return false;
        }
        let m = g.members.remove(from);
        g.members.insert(to, m);
        true
    }

    /// Renames a group; a blank name restores `Group N`.
    pub fn rename_group(&mut self, id: GroupId, name: &str) -> bool {
        let fallback = self.free_group_name();
        match self.group_mut(id) {
            Some(g) => {
                g.name = group::clean_name(name).unwrap_or(fallback);
                true
            }
            None => false,
        }
    }

    /// Sets a group's send mode.
    pub fn set_group_mode(&mut self, id: GroupId, mode: GroupMode) -> bool {
        self.group_mut(id).map(|g| g.mode = mode).is_some()
    }

    /// Turns the group's shared cookie jar on or off.
    pub fn set_shared_cookies(&mut self, id: GroupId, on: bool) -> bool {
        self.group_mut(id).map(|g| g.shared_cookies = on).is_some()
    }

    /// Replaces the captures member `tab` produces. Every definition is
    /// validated first; nothing changes on an error.
    pub fn set_captures(
        &mut self,
        tab: TabId,
        captures: Vec<CaptureDef>,
    ) -> Result<(), GroupError> {
        if captures.len() > MAX_CAPTURES {
            return Err(GroupError::TooManyCaptures);
        }
        for c in &captures {
            c.validate().map_err(|error| GroupError::Capture {
                name: c.name.clone(),
                error,
            })?;
        }
        let g = self
            .groups
            .iter_mut()
            .find(|g| g.member(tab).is_some())
            .ok_or(GroupError::NotMember)?;
        if let Some(m) = g.members.iter_mut().find(|m| m.tab == tab) {
            m.captures = captures;
        }
        Ok(())
    }

    /// Turns member `tab`'s use of the group's cookie jar on or off (the
    /// per-member opt-out; the jar runs only while the group shares
    /// cookies too). False when `tab` is in no group.
    pub fn set_member_cookies(&mut self, tab: TabId, on: bool) -> bool {
        self.groups
            .iter_mut()
            .find_map(|g| g.members.iter_mut().find(|m| m.tab == tab))
            .map(|m| m.use_cookie_jar = on)
            .is_some()
    }

    /// Deletes a group; its tabs stay open as regular tabs.
    pub fn delete_group(&mut self, id: GroupId) -> Option<RecastGroup> {
        let i = self.groups.iter().position(|g| g.id == id)?;
        Some(self.groups.remove(i))
    }

    /// Deletes groups with no member, except `keep` (just filled).
    fn drop_empty_groups(&mut self, keep: Option<GroupId>) {
        self.groups
            .retain(|g| !g.members.is_empty() || Some(g.id) == keep);
    }

    fn alloc_id(&mut self) -> TabId {
        self.next_id = self.next_id.max(1);
        let id = TabId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }
}

/// Serialisable form of the set.
#[derive(Serialize, Deserialize)]
struct SetRepr {
    #[serde(default, deserialize_with = "super::persist::bounded::vec")]
    tabs: Vec<RecastTab>,
    #[serde(default)]
    active: Option<TabId>,
    #[serde(default)]
    next_id: u64,
    /// Q3 (file version 2); a version-1 file has none.
    #[serde(
        default,
        deserialize_with = "super::persist::bounded::vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    groups: Vec<GroupRepr>,
    #[serde(default, skip_serializing_if = "is_zero")]
    next_group: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl From<RecastSet> for SetRepr {
    fn from(s: RecastSet) -> Self {
        let active = s.active_id();
        Self {
            groups: s.groups.iter().map(GroupRepr::from).collect(),
            next_group: s.next_group,
            tabs: s.tabs,
            active,
            next_id: s.next_id,
        }
    }
}

impl From<SetRepr> for RecastSet {
    /// Re-establishes invariants on (possibly hand-edited) project data:
    /// ids are unique and non-zero, `next_id` is past every id, and the
    /// active tab exists. Groups are repaired the same way (Q3): a member
    /// whose tab does not exist goes, a second membership of a tab goes (the
    /// first group wins), a capture that does not validate goes (the group
    /// stays), bounds are applied, empty groups go and duplicate or zero
    /// group ids are renumbered.
    fn from(r: SetRepr) -> Self {
        let mut set = Self {
            tabs: Vec::with_capacity(r.tabs.len()),
            active: None,
            next_id: r.next_id.max(1),
            groups: Vec::new(),
            next_group: r.next_group.max(1),
        };
        let max_id = r.tabs.iter().map(|t| t.id.0).max().unwrap_or(0);
        set.next_id = set.next_id.max(max_id.saturating_add(1));
        let active_pos = r.active.and_then(|a| r.tabs.iter().position(|t| t.id == a));
        // Ids near `u64::MAX` would make `alloc_id` saturate and hand out
        // duplicates after a few new tabs: renumber every tab from 1 instead
        // (no real session gets anywhere near 2^63 tabs).
        let renumber = set.next_id > u64::MAX / 2;
        if renumber {
            set.next_id = 1;
        }
        let mut seen = HashSet::new();
        // Saved id → the id the first tab saved under it has now, so group
        // members follow a renumbered tab.
        let mut remap: HashMap<TabId, TabId> = HashMap::new();
        for mut tab in r.tabs {
            let saved = tab.id;
            if renumber {
                tab.id = TabId(0);
            }
            if tab.id.0 == 0 || !seen.insert(tab.id) {
                tab.id = set.alloc_id();
                seen.insert(tab.id);
            }
            remap.entry(saved).or_insert(tab.id);
            set.tabs.push(tab);
        }
        // Tabs keep their order, so the index in `r.tabs` is the index here.
        set.active = active_pos.or_else(|| (!set.tabs.is_empty()).then_some(0));
        set.restore_groups(r.groups, &remap);
        set
    }
}

impl RecastSet {
    /// Rebuilds the groups from their saved form (see `From<SetRepr>`).
    fn restore_groups(&mut self, saved: Vec<GroupRepr>, remap: &HashMap<TabId, TabId>) {
        let mut taken: HashSet<TabId> = HashSet::new();
        let mut ids: HashSet<GroupId> = HashSet::new();
        let max_gid = saved.iter().map(|g| g.id.0).max().unwrap_or(0);
        self.next_group = self.next_group.max(max_gid.saturating_add(1));
        if self.next_group > u64::MAX / 2 {
            self.next_group = 1;
            ids.clear();
        }
        let renumber_all = max_gid > u64::MAX / 2;
        for g in saved {
            if self.groups.len() >= MAX_GROUPS {
                break;
            }
            let mut members: Vec<GroupMember> = Vec::new();
            for m in g.members {
                let Some(tab) = remap.get(&m.tab).copied() else {
                    continue;
                };
                if members.len() >= MAX_MEMBERS || !taken.insert(tab) {
                    continue;
                }
                let captures = m
                    .captures
                    .into_iter()
                    .filter(|c| c.validate().is_ok())
                    .take(MAX_CAPTURES)
                    .collect();
                members.push(GroupMember {
                    tab,
                    captures,
                    use_cookie_jar: m.use_cookie_jar,
                });
            }
            if members.is_empty() {
                continue;
            }
            let mut id = g.id;
            if renumber_all || id.0 == 0 || !ids.insert(id) {
                id = GroupId(self.next_group);
                self.next_group = self.next_group.saturating_add(1);
                ids.insert(id);
            }
            let name = group::clean_name(&g.name).unwrap_or_else(|| self.free_group_name());
            self.groups.push(RecastGroup {
                id,
                name,
                mode: g.mode,
                members,
                shared_cookies: g.shared_cookies,
            });
        }
    }
}
